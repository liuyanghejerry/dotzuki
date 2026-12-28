#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use std::sync::atomic::{AtomicU32, Ordering};

    static NEXT_ID: AtomicU32 = AtomicU32::new(0);

    struct TestDir(PathBuf);

    impl TestDir {
        fn new(name: &str) -> Self {
            let id = NEXT_ID.fetch_add(1, Ordering::SeqCst);
            let dir = std::env::temp_dir().join(format!(
                "dotzuki-cli-mcp-{name}-{}-{id}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn seed_tutorial_project(name: &str) -> (TestDir, PathBuf) {
        let tmp = TestDir::new(name);
        let proj = crate::scaffold::run(
            "mcp-game",
            Some(&tmp.0),
            Some("MCP Game"),
            Some("your-first-game"),
        )
        .expect("scaffold tutorial project");
        (tmp, proj)
    }

    #[test]
    fn mcp_stdio_supports_newline_and_content_length_framing() {
        let (_tmp, proj) = seed_tutorial_project("framing");

        let init_req = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "protocolVersion": "2024-11-05" }
        })
        .to_string();
        let notif = json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized"
        })
        .to_string();
        let list_req = json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/list"
        })
        .to_string();

        let input = format!(
            "{init_req}\n{notif}\nContent-Length: {}\r\n\r\n{list_req}",
            list_req.len()
        );
        let mut reader = Cursor::new(input.into_bytes());
        let mut output = Vec::new();
        serve_stream(&mut reader, &mut output, &proj).unwrap();

        let out_str = String::from_utf8(output).unwrap();
        // First response is newline-framed; notification produced no response;
        // second response is Content-Length framed!
        assert!(out_str.contains("\"serverInfo\""), "{out_str}");
        assert!(out_str.contains("Content-Length: "), "{out_str}");
        assert!(out_str.contains("\"simulate_battle\""), "{out_str}");
        assert!(out_str.contains("\"headless_playtest\""), "{out_str}");
    }

    #[test]
    fn mcp_full_closed_loop_tool_roundtrips() {
        let (_tmp, proj) = seed_tutorial_project("roundtrip");

        let call = |id: u32, tool: &str, args: Value| -> Value {
            let req = json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": "tools/call",
                "params": { "name": tool, "arguments": args }
            });
            handle_rpc_request(&req, &proj).expect("response")
        };

        // 1. project_overview
        let ov = call(1, "project_overview", json!({}));
        assert_eq!(ov["result"]["isError"], false, "{ov}");
        let ov_json: Value =
            serde_json::from_str(ov["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(ov_json["name"], "MCP Game");
        assert!(!ov_json["maps"].as_array().unwrap().is_empty());

        // 2. check_project passes cleanly on fresh tutorial scaffold
        let chk = call(2, "check_project", json!({}));
        let chk_json: Value =
            serde_json::from_str(chk["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(chk_json["ok"], true, "{chk_json}");

        // 3. write_record rejects bad schema types, accepts valid record, and read_record reads it back
        let bad_rec = call(
            3,
            "write_record",
            json!({
                "table": "monsters",
                "id": "wolf",
                "record": { "name": "Wolf", "hp": "wrong-type" }
            }),
        );
        assert_eq!(bad_rec["result"]["isError"], true, "{bad_rec}");

        let ok_rec = call(
            4,
            "write_record",
            json!({
                "table": "monsters",
                "id": "wolf",
                "record": {
                    "id": "wolf", "name": "Dire Wolf",
                    "hp": 42, "mp": 0, "atk": 11, "def": 6, "spd": 9,
                    "element": "None", "skills": ["slash"]
                }
            }),
        );
        assert_eq!(ok_rec["result"]["isError"], false, "{ok_rec}");

        // 3b. write_record rejects conflicting inner `id` (`"goblin"` written to `"slime"`)
        //     and rejects sibling duplicate `id` collisions across files!
        let mismatch_id = call(
            40,
            "write_record",
            json!({
                "table": "monsters",
                "id": "slime",
                "record": {
                    "id": "goblin", "name": "Impostor",
                    "hp": 20, "mp": 0, "atk": 5, "def": 3, "spd": 4,
                    "element": "None", "skills": ["slash"]
                }
            }),
        );
        assert_eq!(mismatch_id["result"]["isError"], true, "{mismatch_id}");

        fs::write(
            proj.join("data/monsters/legacy_file.json"),
            r#"{"id":"dup_monster","name":"Legacy","hp":10,"mp":0,"atk":3,"def":2,"spd":2}"#,
        )
        .unwrap();
        let dup_sib = call(
            41,
            "write_record",
            json!({
                "table": "monsters",
                "id": "dup_monster",
                "record": {
                    "id": "dup_monster", "name": "Clashing",
                    "hp": 15, "mp": 0, "atk": 4, "def": 2, "spd": 3,
                    "element": "None", "skills": ["slash"]
                }
            }),
        );
        assert_eq!(dup_sib["result"]["isError"], true, "{dup_sib}");
        assert!(!proj.join("data/monsters/dup_monster.json").exists());
        let _ = fs::remove_file(proj.join("data/monsters/legacy_file.json"));

        let rd_rec = call(
            5,
            "read_record",
            json!({ "table": "monsters", "id": "wolf" }),
        );
        assert!(rd_rec["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("Dire Wolf"));

        // 4. write_scene rejects broken DSL syntax and accepts valid DSL
        let bad_scene = call(
            6,
            "write_scene",
            json!({
                "path": "assets/scenes/broken.scene",
                "content": "game_scene Broken { @storylines { {{{ }"
            }),
        );
        assert_eq!(bad_scene["result"]["isError"], true, "{bad_scene}");
        assert!(!proj.join("assets/scenes/broken.scene").exists());

        let ok_scene = call(
            7,
            "write_scene",
            json!({
                "path": "assets/scenes/bonus.scene",
                "content": "game_scene Bonus {\n  @storyline(\"greet\") {\n    @speaker(\"Wolf\") { \"Awooo!\" }\n  }\n}\n"
            }),
        );
        assert_eq!(ok_scene["result"]["isError"], false, "{ok_scene}");

        // 4b. write_scene resolves cross-file `@import` against the full project DSL
        let common_lib = call(
            70,
            "write_scene",
            json!({
                "path": "assets/scenes/common.scene",
                "content": "game_scene Common {\n  @storyline(\"shared_greeting\") {\n    @speaker(\"Guide\") { \"Hello from common!\" }\n  }\n}\n"
            }),
        );
        assert_eq!(common_lib["result"]["isError"], false, "{common_lib}");
        let importing_scene = call(
            71,
            "write_scene",
            json!({
                "path": "assets/scenes/bonus.scene",
                "content": "@import \"common.scene\"\n\ngame_scene Bonus {\n  @storyline(\"greet\") {\n    shared_greeting()\n    @speaker(\"Wolf\") { \"Awooo!\" }\n  }\n}\n"
            }),
        );
        assert_eq!(
            importing_scene["result"]["isError"], false,
            "write_scene must resolve @import against project scenes: {importing_scene}"
        );
        let ov_after = call(72, "project_overview", json!({}));
        let ov_after_json: Value =
            serde_json::from_str(ov_after["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        let bonus_entry = ov_after_json["scenes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["path"] == "assets/scenes/bonus.scene")
            .expect("bonus.scene listed in project_overview");
        assert_eq!(bonus_entry["scene_name"], "Bonus", "{bonus_entry}");
        assert!(bonus_entry.get("parse_error").is_none(), "{bonus_entry}");

        // 5. read_rules & write_rules validation
        let rules_rd = call(8, "read_rules", json!({}));
        assert_eq!(rules_rd["result"]["isError"], false);
        let bad_rules = call(9, "write_rules", json!({ "content": "Ruleset(types: [" }));
        assert_eq!(bad_rules["result"]["isError"], true);

        // 6. inspect_map & write_map_objects
        let map_res = call(10, "inspect_map", json!({ "map": "Hometown" }));
        assert_eq!(map_res["result"]["isError"], false, "{map_res}");
        let map_json: Value =
            serde_json::from_str(map_res["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        assert!(map_json["ascii_grid"].as_str().unwrap().contains('W'));
        assert!(map_json["ascii_grid"].as_str().unwrap().contains('N'));

        // 7. simulate_battle against our newly written 'wolf' enemy
        let sim_res = call(
            11,
            "simulate_battle",
            json!({ "encounter": "wolf", "runs": 25, "seed": 7 }),
        );
        assert_eq!(sim_res["result"]["isError"], false, "{sim_res}");
        let sim_json: Value =
            serde_json::from_str(sim_res["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        assert_eq!(sim_json["runs"], 25);
        assert!(sim_json["win_rate"].as_f64().unwrap() > 0.5);

        // 8. headless_playtest returns PlaytestReport JSON + base64 PNG image block
        let play_res = call(
            12,
            "headless_playtest",
            json!({ "steps": "auto_advance:45, hold:Down:16" }),
        );
        assert_eq!(play_res["result"]["isError"], false, "{play_res}");
        let blocks = play_res["result"]["content"].as_array().unwrap();
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0]["type"], "text");
        assert_eq!(blocks[1]["type"], "image");
        assert_eq!(blocks[1]["mimeType"], "image/png");
        let decoded_png = base64::engine::general_purpose::STANDARD
            .decode(blocks[1]["data"].as_str().unwrap())
            .unwrap();
        assert_eq!(&decoded_png[0..4], b"\x89PNG");
    }

    #[cfg(unix)]
    #[test]
    fn mcp_enforces_canonical_project_boundaries_against_symlinks_and_manifest_escapes() {
        use std::os::unix::fs::symlink;

        let (_tmp, proj) = seed_tutorial_project("boundary");
        let outside = TestDir::new("outside-secret");
        let outside_scene = outside.0.join("escaped.scene");
        let outside_rules = outside.0.join("escaped.ron");
        let outside_dir = outside.0.join("sub");
        fs::create_dir_all(&outside_dir).unwrap();

        let call = |id: u32, tool: &str, args: Value| -> Value {
            let req = json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": "tools/call",
                "params": { "name": tool, "arguments": args }
            });
            handle_rpc_request(&req, &proj).expect("response")
        };

        // 1. Dangling symlink inside `assets/scenes/` pointing outside project root
        fs::create_dir_all(proj.join("assets/scenes")).unwrap();
        symlink(&outside_scene, proj.join("assets/scenes/dangling.scene")).unwrap();
        let sym_file_res = call(
            1,
            "write_scene",
            json!({
                "path": "assets/scenes/dangling.scene",
                "content": "game_scene Evil {\n  @storyline(\"main\") { @speaker(\"X\") { \"Hi\" } }\n}\n"
            }),
        );
        assert_eq!(sym_file_res["result"]["isError"], true, "{sym_file_res}");
        assert!(
            !outside_scene.exists(),
            "must never follow symlink outside project"
        );

        // 2. Directory symlink inside `assets/scenes/linked_dir` pointing outside project root
        symlink(&outside_dir, proj.join("assets/scenes/linked_dir")).unwrap();
        let sym_dir_res = call(
            2,
            "write_scene",
            json!({
                "path": "assets/scenes/linked_dir/evil.scene",
                "content": "game_scene Evil {\n  @storyline(\"main\") { @speaker(\"X\") { \"Hi\" } }\n}\n"
            }),
        );
        assert_eq!(sym_dir_res["result"]["isError"], true, "{sym_dir_res}");
        assert!(!outside_dir.join("evil.scene").exists());

        // 3. Manifest-derived paths (`battle.rules` absolute path & table `dir` with `..`)
        let manifest_path = proj.join(".dotzuki-editor.json");
        let mut manifest_json: Value =
            serde_json::from_str(&fs::read_to_string(&manifest_path).unwrap()).unwrap();
        manifest_json["battle"]["rules"] = Value::String(outside_rules.display().to_string());
        if let Some(tables) = manifest_json["activities"]
            .as_array_mut()
            .and_then(|acts| acts.iter_mut().find(|a| a["type"] == "data"))
            .and_then(|a| a["config"]["tables"].as_array_mut())
        {
            tables[0]["dir"] = Value::String("../../../escaped_table".into());
        }
        fs::write(
            &manifest_path,
            serde_json::to_string_pretty(&manifest_json).unwrap(),
        )
        .unwrap();

        let esc_rules = call(
            3,
            "write_rules",
            json!({ "content": "Ruleset(types: [\"Fire\"], effects: [])" }),
        );
        assert_eq!(esc_rules["result"]["isError"], true, "{esc_rules}");
        assert!(!outside_rules.exists());

        let esc_rec = call(
            4,
            "write_record",
            json!({
                "table": "heroes",
                "id": "pwn",
                "record": { "name": "Pwn", "hp": 10, "mp": 5, "atk": 5, "def": 5, "spd": 5, "element": "None", "skills": [] }
            }),
        );
        assert_eq!(esc_rec["result"]["isError"], true, "{esc_rec}");
    }

    #[test]
    fn mcp_write_record_rejects_noncanonical_and_duplicate_numeric_ids() {
        let (_tmp, proj) = seed_tutorial_project("numeric-record-id-uniqueness");
        let manifest_path = proj.join(".dotzuki-editor.json");
        let mut manifest_json: Value =
            serde_json::from_str(&fs::read_to_string(&manifest_path).unwrap()).unwrap();
        manifest_json["activities"]
            .as_array_mut()
            .and_then(|acts| acts.iter_mut().find(|a| a["type"] == "data"))
            .and_then(|a| a["config"]["tables"].as_array_mut())
            .unwrap()
            .push(json!({
                "id": "Dex",
                "dir": "dex",
                "idField": "id",
                "fields": [
                    { "key": "id", "type": "integer", "required": true },
                    { "key": "name", "type": "string", "required": true }
                ]
            }));
        fs::write(
            &manifest_path,
            serde_json::to_string_pretty(&manifest_json).unwrap(),
        )
        .unwrap();

        let call = |id: u64, tool: &str, arguments: Value| -> Value {
            let req = json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": "tools/call",
                "params": { "name": tool, "arguments": arguments }
            });
            handle_rpc_request(&req, &proj).expect("response")
        };

        // 1. Canonical `"1"` with omitted `record.id` succeeds and writes `data/dex/1.json` with `"id": 1`.
        let ok_one = call(
            1,
            "write_record",
            json!({ "table": "Dex", "id": "1", "record": { "name": "Sprout" } }),
        );
        assert_ne!(ok_one["result"]["isError"], Value::Bool(true), "{ok_one}");
        assert!(proj.join("data/dex/1.json").is_file());

        // 2. Noncanonical `"01"` or `"+1"` with omitted `record.id` MUST be rejected before writing!
        for bad_id in ["01", "+1", "001"] {
            let bad_res = call(
                2,
                "write_record",
                json!({ "table": "Dex", "id": bad_id, "record": { "name": "Clone" } }),
            );
            assert_eq!(
                bad_res["result"]["isError"], true,
                "expected noncanonical numeric id '{bad_id}' to fail, got {bad_res}"
            );
            assert!(!proj.join(format!("data/dex/{bad_id}.json")).exists());
        }

        // 3. Even if a legacy file `legacy_two.json` on disk already owns `"id": 2`,
        //    writing `"2"` MUST reject the duplicate numeric ID!
        fs::write(
            proj.join("data/dex/legacy_two.json"),
            r#"{"id": 2, "name": "ExistingTwo"}"#,
        )
        .unwrap();
        let dup_two = call(
            3,
            "write_record",
            json!({ "table": "Dex", "id": "2", "record": { "name": "DuplicateTwo" } }),
        );
        assert_eq!(dup_two["result"]["isError"], true, "{dup_two}");
        assert!(!proj.join("data/dex/2.json").exists());
    }

    #[test]
    fn mcp_inspect_map_and_write_map_objects_reject_symlinked_sidecars_and_oversized_tmx() {
        let (tmp, proj) = seed_tutorial_project("map-security-and-bounds");
        let call = |id: u64, tool: &str, arguments: Value| -> Value {
            let req = json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": "tools/call",
                "params": { "name": tool, "arguments": arguments }
            });
            handle_rpc_request(&req, &proj).expect("response")
        };

        let map_dir = proj.join("data/maps/Hometown");

        // 1. Malformed oversized TMX dimensions (`1_000_000_000 x 1_000_000_000` with empty data)
        //    must return a clean tool error without overflowing `width * height` or exhausting memory!
        let orig_tmx = fs::read_to_string(map_dir.join("map.tmx.json")).unwrap();
        fs::write(
            map_dir.join("map.tmx.json"),
            r#"{"width":1000000000,"height":1000000000,"tilewidth":16,"tileheight":16,"layers":[]}"#,
        )
        .unwrap();
        let huge_res = call(1, "inspect_map", json!({ "map": "Hometown" }));
        assert_eq!(huge_res["result"]["isError"], true, "{huge_res}");
        assert!(
            huge_res["result"]["content"][0]["text"]
                .as_str()
                .unwrap_or("")
                .contains("invalid or oversized map dimensions"),
            "{huge_res}"
        );
        fs::write(map_dir.join("map.tmx.json"), &orig_tmx).unwrap();

        // 2. Malformed `objects.json` schema (valid JSON, invalid `MapObjects` such as a string NPC
        //    coordinate) must return an explicit schema error naming the sidecar path instead of
        //    silently rendering an empty entity overlay!
        let obj_path = map_dir.join("objects.json");
        let saved_valid_obj = fs::read_to_string(&obj_path).unwrap();
        fs::write(
            &obj_path,
            r#"{"npcs":[{"id":1,"name":"Good","x":1,"y":1},{"id":2,"name":"BadCoord","x":"oops","y":2}]}"#,
        )
        .unwrap();
        let bad_schema_res = call(99, "inspect_map", json!({ "map": "Hometown" }));
        assert_eq!(
            bad_schema_res["result"]["isError"], true,
            "invalid MapObjects sidecar must fail inspect_map, got {bad_schema_res}"
        );
        let bad_schema_msg = bad_schema_res["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or("");
        assert!(
            bad_schema_msg.contains("invalid map objects schema")
                && bad_schema_msg.contains("objects.json"),
            "expected sidecar schema error naming objects.json, got: {bad_schema_msg}"
        );
        fs::write(&obj_path, saved_valid_obj).unwrap();

        // 3. Symlinked `objects.json` or `map.tmx.json` pointing outside the project must be rejected!
        #[cfg(unix)]
        {
            let outside = tmp.0.join("outside-secret.json");
            fs::write(
                &outside,
                r#"{"npcs":[{"id":99,"name":"Leaked","x":0,"y":0}]}"#,
            )
            .unwrap();

            let obj_path = map_dir.join("objects.json");
            let orig_obj = fs::read_to_string(&obj_path).unwrap();
            fs::remove_file(&obj_path).unwrap();
            std::os::unix::fs::symlink(&outside, &obj_path).unwrap();

            let sym_obj_res = call(2, "inspect_map", json!({ "map": "Hometown" }));
            assert_eq!(sym_obj_res["result"]["isError"], true, "{sym_obj_res}");
            fs::remove_file(&obj_path).unwrap();
            fs::write(&obj_path, orig_obj).unwrap();

            let tmx_path = map_dir.join("map.tmx.json");
            fs::remove_file(&tmx_path).unwrap();
            std::os::unix::fs::symlink(&outside, &tmx_path).unwrap();

            let sym_tmx_inspect = call(3, "inspect_map", json!({ "map": "Hometown" }));
            assert_eq!(
                sym_tmx_inspect["result"]["isError"], true,
                "{sym_tmx_inspect}"
            );
            let sym_tmx_write = call(
                4,
                "write_map_objects",
                json!({ "map": "Hometown", "objects": { "npcs": [], "warps": [], "signs": [] } }),
            );
            assert_eq!(sym_tmx_write["result"]["isError"], true, "{sym_tmx_write}");
        }
    }

    #[test]
    fn mcp_simulate_battle_and_headless_playtest_reject_out_of_range_counts_without_truncating() {
        let (_tmp, proj) = seed_tutorial_project("mcp-sim-bounds");
        let call = |id: u64, tool: &str, arguments: Value| -> Value {
            let req = json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": "tools/call",
                "params": { "name": tool, "arguments": arguments }
            });
            handle_rpc_request(&req, &proj).expect("response")
        };

        // 1. 2^32 (`4_294_967_296`) MUST NOT wrap `as u32` to 0 -> 1 run!
        for bad_args in [
            json!({ "encounter": "slime", "runs": 4_294_967_296u64 }),
            json!({ "encounter": "slime", "runs": 0 }),
            json!({ "encounter": "slime", "runs": -5 }),
            json!({ "encounter": "slime", "max_turns": 4_294_967_296u64 }),
            json!({ "encounter": "slime", "runs": 10_000, "max_turns": 2_000 }),
            json!({ "encounter": "slime", "party_level": 999 }),
        ] {
            let res = call(10, "simulate_battle", bad_args.clone());
            assert_eq!(
                res["result"]["isError"], true,
                "expected out-of-range simulate_battle error for {bad_args}, got {res}"
            );
        }

        // 2. `headless_playtest` rejects 2^32 `frames`, oversized `steps` budgets, and partial coords!
        for bad_playtest in [
            json!({ "frames": 4_294_967_296u64 }),
            json!({ "frames": 0 }),
            json!({ "steps": "frames:30000,frames:20000" }),
            json!({ "steps": "move:Right:10000" }),
            json!({ "frames": 10, "player_x": 2 }),
        ] {
            let res = call(11, "headless_playtest", bad_playtest.clone());
            assert_eq!(
                res["result"]["isError"], true,
                "expected out-of-range headless_playtest error for {bad_playtest}, got {res}"
            );
        }

        // 3. Even when `Move` tile count is only 600, on a 128px-tile map (`600 * 64 = 38,400`
        //    actual frames > `36,000`), live `max_frames` enforcement stops the playtest!
        let big_map_dir = proj.join("data/maps/Big128");
        fs::create_dir_all(&big_map_dir).unwrap();
        fs::write(
            big_map_dir.join("map.tmx.json"),
            r#"{"width":2,"height":2,"tilewidth":128,"tileheight":128,"layers":[{"name":"ground","type":"tilelayer","width":2,"height":2,"data":[1,1,1,1]},{"name":"collision","type":"tilelayer","width":2,"height":2,"data":[0,1,0,1]}],"tilesets":[{"firstgid":1,"name":"ts","tilewidth":128,"tileheight":128,"tilecount":1}]}"#,
        )
        .unwrap();
        let mut tile128 = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut tile128, 128, 128);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            enc.write_header()
                .unwrap()
                .write_image_data(&vec![90u8; 128 * 128 * 4])
                .unwrap();
        }
        fs::write(big_map_dir.join("tileset.png"), tile128).unwrap();
        let big_res = call(
            12,
            "headless_playtest",
            json!({ "map": "Big128", "player_x": 0, "player_y": 0, "steps": "move:Right:600" }),
        );
        assert_eq!(big_res["result"]["isError"], true, "{big_res}");
        assert!(
            big_res["result"]["content"][0]["text"]
                .as_str()
                .unwrap_or("")
                .contains("exceeded maximum frame budget"),
            "expected actual movement frame budget rejection on 128px map, got {big_res}"
        );
    }
}
