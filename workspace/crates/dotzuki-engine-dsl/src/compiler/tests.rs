#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;
    use std::time::Duration;

    // ── helpers ────────────────────────────────────────────────────────────

    fn tmp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("dsl_test_{}", name));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn cleanup(dir: &PathBuf) {
        let _ = fs::remove_dir_all(dir);
    }

    // ═══════════════════════════════════════════════════════════════════════
    // discover_dsl_files tests (5)
    // ═══════════════════════════════════════════════════════════════════════

    #[test]
    fn test_discover_finds_scene_files() {
        let dir = tmp_dir("discover_scene_files");
        fs::write(dir.join("a.scene"), "game_scene A {}").unwrap();
        fs::write(dir.join("b.scene"), "game_scene B {}").unwrap();
        fs::write(dir.join("c.scene"), "game_scene C {}").unwrap();

        let files = discover_dsl_files(&dir);
        assert_eq!(files.len(), 3, "Should find 3 .scene files");
        assert_eq!(files[0].0, "scene");
        assert_eq!(files[1].0, "scene");
        assert_eq!(files[2].0, "scene");
        // Verify sorted order
        assert!(files[0].1.ends_with("a.scene"));
        assert!(files[1].1.ends_with("b.scene"));
        assert!(files[2].1.ends_with("c.scene"));

        cleanup(&dir);
    }

    #[test]
    fn test_discover_empty_dir() {
        let dir = tmp_dir("discover_empty");
        let files = discover_dsl_files(&dir);
        assert!(files.is_empty(), "Empty dir should return empty Vec");
        cleanup(&dir);
    }

    #[test]
    fn test_discover_nonexistent_dir() {
        let dir = PathBuf::from("/tmp/dsl_test_nonexistent_xyz123");
        let files = discover_dsl_files(&dir);
        assert!(
            files.is_empty(),
            "Nonexistent dir should return empty Vec, not panic"
        );
    }

    #[test]
    fn test_discover_skips_hidden() {
        let dir = tmp_dir("discover_hidden");
        // Create a visible directory containing a hidden .scene file
        let subdir = dir.join("visible");
        fs::create_dir_all(&subdir).unwrap();
        fs::write(subdir.join(".hidden.scene"), "game_scene Hidden {}").unwrap();
        fs::write(subdir.join("normal.scene"), "game_scene Normal {}").unwrap();

        let files = discover_dsl_files(&dir);
        assert_eq!(files.len(), 1, "Should find only 1 non-hidden .scene file");
        assert!(
            files[0].1.ends_with("normal.scene"),
            "Should be normal.scene"
        );
        cleanup(&dir);
    }

    #[test]
    fn test_discover_mixed_extensions() {
        let dir = tmp_dir("discover_mixed");
        fs::write(dir.join("intro.scene"), "game_scene Intro {}").unwrap();
        fs::write(dir.join("menu.gui"), "screen Menu {}").unwrap();
        fs::write(dir.join("dark.theme"), "@theme dark {}").unwrap();
        fs::write(dir.join("retro.style"), "@style retro {}").unwrap();
        fs::write(dir.join("readme.txt"), "not a dsl file").unwrap();

        let files = discover_dsl_files(&dir);
        assert_eq!(files.len(), 4, "Should find 4 DSL files, skip .txt");

        let exts: Vec<&str> = files.iter().map(|(ext, _)| ext.as_str()).collect();
        assert!(exts.contains(&"scene"));
        assert!(exts.contains(&"gui"));
        assert!(exts.contains(&"theme"));
        assert!(exts.contains(&"style"));
        cleanup(&dir);
    }

    // ═══════════════════════════════════════════════════════════════════════
    // content_hash tests (4)
    // ═══════════════════════════════════════════════════════════════════════

    #[test]
    fn test_content_hash_same_input() {
        let s = "Hello, world! This is a test string.\nWith multiple lines.\n";
        let h1 = content_hash(s);
        let h2 = content_hash(s);
        assert_eq!(h1, h2, "Same input should produce same hash");
    }

    #[test]
    fn test_content_hash_different_input() {
        let h1 = content_hash("alpha");
        let h2 = content_hash("beta");
        assert_ne!(h1, h2, "Different inputs should produce different hashes");
    }

    #[test]
    fn test_content_hash_empty() {
        let h = content_hash("");
        // Empty string should produce a valid u64 (no panic)
        assert!(h > 0 || h == 0, "Empty string should produce a hash");
    }

    #[test]
    fn test_content_hash_non_ascii() {
        let h = content_hash("こんにちは世界 🌍 — em dash and Unicode");
        // Non-ASCII should not panic
        assert!(h > 0 || h == 0, "Non-ASCII string should produce a hash");
    }

    // ═══════════════════════════════════════════════════════════════════════
    // compile_dsl_file tests (3)
    // ═══════════════════════════════════════════════════════════════════════

    #[test]
    fn test_compile_scene_to_js() {
        let out_dir = tmp_dir("compile_scene_js");
        let content = "\
game_scene Test {
  @storylines {
    @speaker(\"NPC\") { \"Hello\" }
  }
}";
        let result = compile_dsl_file("scene", content, "test.scene", &out_dir);
        assert!(
            result.is_ok(),
            "Compilation should succeed: {:?}",
            result.err()
        );
        if let Ok(CompileOutput::Scene { js, .. }) = result {
            assert!(
                js.contains("storyline_main"),
                "JS should contain storyline_main, got:\n{}",
                js
            );
            assert!(
                js.contains("game.showText"),
                "JS should contain game.showText, got:\n{}",
                js
            );
        } else {
            panic!("Expected Scene output");
        }
        cleanup(&out_dir);
    }

    #[test]
    fn test_compile_scene_error() {
        let out_dir = tmp_dir("compile_scene_error");
        // Completely invalid content that the lexer cannot parse
        let content = "not valid dsl content @ # $ % ^";
        let result = compile_dsl_file("scene", content, "bad.scene", &out_dir);
        assert!(result.is_err(), "Invalid DSL should produce an Err");
        assert!(
            !result.unwrap_err().is_empty(),
            "Error message should be non-empty"
        );
        cleanup(&out_dir);
    }

    #[test]
    fn test_compile_scene_with_onload_to_js() {
        let out_dir = tmp_dir("compile_scene_onload");
        let content = "\
game_scene StartTown {
  @load {
    @if (game.getFlag(\"EVENT_X\")) {
      game.setFlag(\"EVENT_Y\")
    }
  }
  @storyline(\"talkProf\") {
    @trigger(map = \"StartTown\", npc = \"Prof\")
    @speaker(\"Prof\") { \"Hello!\" }
  }
}";
        let result = compile_dsl_file("scene", content, "start.scene", &out_dir);
        assert!(
            result.is_ok(),
            "Compilation should succeed: {:?}",
            result.err()
        );
        if let Ok(CompileOutput::Scene { js, .. }) = result {
            assert!(
                js.contains("export async function StartTownOnLoad()"),
                "JS should contain StartTownOnLoad, got:\n{}",
                js
            );
            assert!(
                js.contains("export async function storyline_talkProf()"),
                "JS should contain storyline_talkProf, got:\n{}",
                js
            );
            assert!(
                js.contains("game.getFlag"),
                "JS should contain the getFlag call, got:\n{}",
                js
            );
        } else {
            panic!("Expected Scene output");
        }
        cleanup(&out_dir);
    }

    #[test]
    fn test_compile_gui_to_json() {
        let out_dir = tmp_dir("compile_gui_json");
        let content = "\
screen MainMenu {
  panel {
    text(\"Hello\") {}
  }
}";
        let result = compile_dsl_file("gui", content, "test.gui", &out_dir);
        assert!(
            result.is_ok(),
            "Compilation should succeed: {:?}",
            result.err()
        );
        if let Ok(CompileOutput::UILayout { json, .. }) = result {
            assert!(json.contains("Hello"), "JSON should contain text content");
            assert!(json.contains("\"type\""), "JSON should contain type field");
        } else {
            panic!("Expected UILayout output");
        }
        cleanup(&out_dir);
    }

    // ═══════════════════════════════════════════════════════════════════════
    // generate_embedded_module tests (2)
    // ═══════════════════════════════════════════════════════════════════════

    #[test]
    fn test_generate_one_scene() {
        let out_dir = tmp_dir("generate_one_scene");
        let scenes: Vec<(String, String, String)> = vec![(
            "intro".to_string(),
            "fake_js".to_string(),
            "intro.scene".to_string(),
        )];
        generate_embedded_module(&out_dir, &scenes, &[], &[], &[]);

        let content = fs::read_to_string(out_dir.join("embedded_scenes.rs"))
            .expect("Should write embedded_scenes.rs");
        assert!(
            content.contains("include_str!"),
            "Output should contain include_str!"
        );
        assert!(
            content.contains("SCENE_JS_0"),
            "Output should contain SCENE_JS_0"
        );
        assert!(
            content.contains("register_scene_js"),
            "Output should contain register_scene_js"
        );
        cleanup(&out_dir);
    }

    #[test]
    fn test_generate_zero_scenes() {
        let out_dir = tmp_dir("generate_zero_scenes");
        generate_embedded_module(&out_dir, &[], &[], &[], &[]);

        let content = fs::read_to_string(out_dir.join("embedded_scenes.rs"))
            .expect("Should write embedded_scenes.rs");
        // When all vecs are empty, the function uses `_registrar` as param name
        assert!(
            content.contains("_registrar"),
            "Empty output should use _registrar parameter"
        );
        assert!(
            !content.contains("include_str!"),
            "Empty output should not contain include_str!"
        );
        assert!(
            !content.contains("SCENE_JS_"),
            "Empty output should not contain SCENE_JS_"
        );
        cleanup(&out_dir);
    }

    // ═══════════════════════════════════════════════════════════════════════
    // write_if_changed tests (3)
    // ═══════════════════════════════════════════════════════════════════════

    #[test]
    fn test_write_if_changed_new_file() {
        let dir = tmp_dir("write_new_file");
        let path = dir.join("output.txt");
        let content = "hello world\n";

        write_if_changed(&path, content);
        assert!(path.exists(), "File should be created");
        let written = fs::read_to_string(&path).unwrap();
        assert_eq!(written, content, "File content should match");
        cleanup(&dir);
    }

    #[test]
    fn test_write_if_changed_same_content() {
        let dir = tmp_dir("write_same");
        let path = dir.join("output.txt");
        let content = "identical content\nsecond line\n";

        // First write
        write_if_changed(&path, content);
        let meta_before = fs::metadata(&path).unwrap();
        let modified_before = meta_before.modified().unwrap();

        // Small sleep to ensure timestamp would differ if file were rewritten
        std::thread::sleep(Duration::from_millis(10));

        // Second write with same content — should be a no-op
        write_if_changed(&path, content);
        let meta_after = fs::metadata(&path).unwrap();
        let modified_after = meta_after.modified().unwrap();

        assert_eq!(
            modified_before, modified_after,
            "File should NOT be rewritten when content is identical"
        );
        let written = fs::read_to_string(&path).unwrap();
        assert_eq!(written, content, "Content should still match");
        cleanup(&dir);
    }

    #[test]
    fn test_write_if_changed_different_content() {
        let dir = tmp_dir("write_different");
        let path = dir.join("output.txt");
        let content_a = "first version\n";
        let content_b = "second version — different!\n";

        write_if_changed(&path, content_a);
        write_if_changed(&path, content_b);

        let written = fs::read_to_string(&path).unwrap();
        assert_eq!(written, content_b, "File should contain updated content");
        cleanup(&dir);
    }

    // ═══════════════════════════════════════════════════════════════════════
    // routing table tests (5)
    // ═══════════════════════════════════════════════════════════════════════

    #[test]
    fn test_routing_table_with_npc_trigger() {
        let out_dir = tmp_dir("routing_npc");
        let content = r#"
game_scene ProfLab {
  @storyline("prof_ask") {
    @trigger(map = "ProfLab", npc = "Prof")
    @speaker("Prof") { "Hello!" }
  }
}
"#;
        let result = compile_dsl_file("scene", content, "prof_lab.scene", &out_dir);
        assert!(
            result.is_ok(),
            "Compilation should succeed: {:?}",
            result.err()
        );
        if let Ok(CompileOutput::Scene { routes, .. }) = result {
            assert_eq!(routes.len(), 1);
            assert_eq!(routes[0].map, "ProfLab");
            assert_eq!(routes[0].npc, Some("Prof".to_string()));
            assert!(!routes[0].on_enter);
            assert_eq!(routes[0].storyline, "prof_ask");
            assert_eq!(routes[0].after, None);
        }
        cleanup(&out_dir);
    }

    #[test]
    fn test_routing_table_on_enter_trigger() {
        let out_dir = tmp_dir("routing_enter");
        let content = r#"
game_scene MartScene {
  @storyline("mart_pickup") {
    @trigger(map = "CityMart", on_enter = true)
    @speaker("Clerk") { "Welcome!" }
  }
}
"#;
        let result = compile_dsl_file("scene", content, "mart.scene", &out_dir);
        assert!(
            result.is_ok(),
            "Compilation should succeed: {:?}",
            result.err()
        );
        if let Ok(CompileOutput::Scene { routes, .. }) = result {
            assert_eq!(routes.len(), 1);
            assert_eq!(routes[0].map, "CityMart");
            assert_eq!(routes[0].npc, None);
            assert!(routes[0].on_enter);
            assert_eq!(routes[0].storyline, "mart_pickup");
        }
        cleanup(&out_dir);
    }

    #[test]
    fn test_routing_table_with_after() {
        let out_dir = tmp_dir("routing_after");
        let content = r#"
game_scene RivalScene {
  @storyline("rival_fight") {
    @trigger(map = "NorthRoute", npc = "Rival", after = "prof_ask")
    @speaker("Rival") { "Let's battle!" }
  }
}
"#;
        let result = compile_dsl_file("scene", content, "rival.scene", &out_dir);
        assert!(
            result.is_ok(),
            "Compilation should succeed: {:?}",
            result.err()
        );
        if let Ok(CompileOutput::Scene { routes, .. }) = result {
            assert_eq!(routes.len(), 1);
            assert_eq!(routes[0].after, Some("prof_ask".to_string()));
        }
        cleanup(&out_dir);
    }

    #[test]
    fn test_routing_table_multiple_storylines() {
        let out_dir = tmp_dir("routing_multi");
        let content = r#"
game_scene MultiScene {
  @storyline("prof_ask") {
    @trigger(map = "ProfLab", npc = "Prof")
    @speaker("Prof") { "Hello!" }
  }
  @storyline("nurse_heal") {
    @trigger(map = "CityCenter", npc = "Nurse")
    @speaker("Nurse") { "Welcome!" }
  }
  @storyline("main") {
    @speaker("NPC") { "Legacy dialog" }
  }
}
"#;
        let result = compile_dsl_file("scene", content, "multi.scene", &out_dir);
        assert!(
            result.is_ok(),
            "Compilation should succeed: {:?}",
            result.err()
        );
        if let Ok(CompileOutput::Scene { routes, .. }) = result {
            assert_eq!(
                routes.len(),
                2,
                "Only triggered storylines should have routes"
            );
            let storylines: Vec<&str> = routes.iter().map(|r| r.storyline.as_str()).collect();
            assert!(storylines.contains(&"prof_ask"));
            assert!(storylines.contains(&"nurse_heal"));
            assert!(
                !storylines.contains(&"main"),
                "main storyline has no trigger, should be excluded"
            );
        }
        cleanup(&out_dir);
    }

    #[test]
    fn test_generate_routing_table_writes_json() {
        let out_dir = tmp_dir("routing_json");
        let routes = vec![
            RouteEntry {
                scene: None,
                map: "ProfLab".into(),
                npc: Some("Prof".into()),
                on_enter: false,
                coords: vec![],
                storyline: "prof_ask".into(),
                after: None,
                priority: None,
            },
            RouteEntry {
                scene: None,
                map: "CityMart".into(),
                npc: None,
                on_enter: true,
                coords: vec![],
                storyline: "mart_pickup".into(),
                after: Some("prof_ask".into()),
                priority: None,
            },
        ];
        generate_routing_table(&out_dir, &routes);

        let json_path = out_dir.join("storyline_routes.json");
        assert!(
            json_path.exists(),
            "storyline_routes.json should be created"
        );
        let json_str = fs::read_to_string(&json_path).unwrap();

        let parsed: serde_json::Value = serde_json::from_str(&json_str).unwrap();
        let arr = parsed["routes"].as_array().unwrap();
        assert_eq!(arr.len(), 2);

        assert_eq!(arr[0]["map"], "ProfLab");
        assert_eq!(arr[0]["npc"], "Prof");
        assert_eq!(arr[0]["storyline"], "prof_ask");
        assert!(arr[0]["after"].is_null());

        assert_eq!(arr[1]["map"], "CityMart");
        assert!(arr[1]["npc"].is_null());
        assert_eq!(arr[1]["onEnter"], true);
        assert_eq!(arr[1]["after"], "prof_ask");

        cleanup(&out_dir);
    }

    // ═══════════════════════════════════════════════════════════════════════
    // merge_search_dirs tests (3)
    // ═══════════════════════════════════════════════════════════════════════

    #[test]
    fn test_merge_search_dirs_env_first() {
        let manifest = PathBuf::from("/nonexistent_manifest_xyz");
        let dirs = merge_search_dirs(Some("/tmp/extra_a:/tmp/extra_b"), &manifest);
        assert!(dirs.len() >= 2, "Should contain the two extra dirs");
        assert_eq!(dirs[0], PathBuf::from("/tmp/extra_a"));
        assert_eq!(dirs[1], PathBuf::from("/tmp/extra_b"));
    }

    #[test]
    fn test_merge_search_dirs_skips_empty_segments() {
        let manifest = PathBuf::from("/nonexistent_manifest_xyz");
        let dirs = merge_search_dirs(Some(":/tmp/extra_a::/tmp/extra_b:"), &manifest);
        assert_eq!(dirs.len(), 2, "Empty segments should be skipped");
    }

    #[test]
    fn test_merge_search_dirs_dedup() {
        let dir = tmp_dir("merge_dedup");
        let assets = dir.join("assets");
        fs::create_dir_all(&assets).unwrap();
        // The crate-assets dir is found by find_search_dirs AND passed via env
        let extra = format!("{}", assets.display());
        let dirs = merge_search_dirs(Some(&extra), &dir);
        let count = dirs.iter().filter(|d| **d == assets).count();
        assert_eq!(count, 1, "Duplicate dirs should be removed");
        cleanup(&dir);
    }

    // ═══════════════════════════════════════════════════════════════════════
    // compile_dirs tests (5)
    // ═══════════════════════════════════════════════════════════════════════

    #[test]
    fn test_compile_dirs_mixed_content() {
        let dir = tmp_dir("compile_dirs_mixed");
        fs::write(
            dir.join("intro.scene"),
            "\
game_scene Intro {
  @storyline(\"prof_ask\") {
    @trigger(map = \"ProfLab\", npc = \"Prof\")
    @speaker(\"Prof\") { \"Hello!\" }
  }
}",
        )
        .unwrap();
        fs::write(
            dir.join("menu.gui"),
            "screen MainMenu {\n  panel {\n    text(\"Hello\") {}\n  }\n}",
        )
        .unwrap();
        fs::write(dir.join("broken.scene"), "game_scene Broken { @@bad }").unwrap();

        let report = compile_dirs(&[dir.as_path()], None);

        assert_eq!(report.scenes.len(), 1, "1 valid scene should compile");
        assert_eq!(report.ui_layouts.len(), 1, "1 gui should compile");
        assert_eq!(
            report.files.len(),
            3,
            "All 3 DSL files should be discovered"
        );
        assert_eq!(report.routes.len(), 1, "Scene should yield 1 route");
        assert_eq!(report.routes[0].storyline, "prof_ask");
        assert!(
            report.scenes[0].1.contains("storyline_prof_ask"),
            "Scene JS should contain storyline_prof_ask, got:\n{}",
            report.scenes[0].1
        );
        assert!(
            report.ui_layouts[0].1.contains("Hello"),
            "UI JSON should contain the text content"
        );
        assert_eq!(
            report.diagnostics.len(),
            1,
            "Broken file should produce 1 diagnostic: {:?}",
            report.diagnostics
        );
        assert!(report.diagnostics[0].contains("Failed to compile"));
        assert!(report.diagnostics[0].contains("broken.scene"));
        cleanup(&dir);
    }

    #[test]
    fn test_compile_dirs_no_disk_writes_when_none() {
        let dir = tmp_dir("compile_dirs_none");
        fs::write(
            dir.join("a.scene"),
            "game_scene A {\n  @storylines {\n    @speaker(\"A\") { \"hi\" }\n  }\n}",
        )
        .unwrap();

        let report = compile_dirs(&[dir.as_path()], None);
        assert_eq!(report.scenes.len(), 1);
        // Nothing may be written next to the sources
        assert!(
            !dir.join("A.js").exists(),
            "None out dir must skip all disk writes"
        );
        cleanup(&dir);
    }

    #[test]
    fn test_compile_dirs_writes_artifacts_when_some() {
        let dir = tmp_dir("compile_dirs_some_src");
        let out_dir = tmp_dir("compile_dirs_some_out");
        fs::write(
            dir.join("a.scene"),
            "game_scene A {\n  @storylines {\n    @speaker(\"A\") { \"hi\" }\n  }\n}",
        )
        .unwrap();

        let report = compile_dirs(&[dir.as_path()], Some(out_dir.as_path()));
        assert_eq!(report.scenes.len(), 1);
        let js_path = out_dir.join("A.js");
        assert!(js_path.exists(), "A.js should be written to the out dir");
        let on_disk = fs::read_to_string(&js_path).unwrap();
        assert_eq!(
            on_disk, report.scenes[0].1,
            "On-disk artifact should match the in-memory JS"
        );
        cleanup(&dir);
        cleanup(&out_dir);
    }

    #[test]
    fn test_compile_dirs_conflicts_in_diagnostics() {
        let dir = tmp_dir("compile_dirs_conflict");
        fs::write(
            dir.join("conflict.scene"),
            "\
game_scene Conflict {
  @storyline(\"prof_ask\") {
    @trigger(map = \"ProfLab\", npc = \"Prof\")
    @speaker(\"Prof\") { \"Hello!\" }
  }
  @storyline(\"rival_challenge\") {
    @trigger(map = \"ProfLab\", npc = \"Prof\")
    @speaker(\"Prof\") { \"Fight!\" }
  }
}",
        )
        .unwrap();

        let report = compile_dirs(&[dir.as_path()], None);
        assert_eq!(report.routes.len(), 2);
        assert_eq!(
            report.diagnostics.len(),
            1,
            "Conflict should produce 1 diagnostic: {:?}",
            report.diagnostics
        );
        assert!(report.diagnostics[0].contains("CONFLICT"));
        assert!(report.diagnostics[0].contains("prof_ask"));
        assert!(report.diagnostics[0].contains("rival_challenge"));
        cleanup(&dir);
    }

    #[test]
    fn test_compile_dirs_nonexistent_dir() {
        let dir = PathBuf::from("/tmp/dsl_test_compile_dirs_nonexistent_xyz123");
        let report = compile_dirs(&[dir.as_path()], None);
        assert!(report.scenes.is_empty());
        assert!(report.files.is_empty());
        assert!(report.diagnostics.is_empty(), "Should not panic or warn");
    }

    #[test]
    fn test_compile_dirs_component_prelude() {
        let dir = tmp_dir("compile_dirs_prelude");
        // Declarations-only prelude: must compile silently (no artifact, no
        // diagnostic) and seed custom component types for screen files.
        fs::write(
            dir.join("components.gui"),
            "component hp_bar {\n  current: expr required\n  max: expr required\n}",
        )
        .unwrap();
        // A screen using the custom component from the prelude: must compile
        // without "'hp_bar' is not a valid component type".
        fs::write(
            dir.join("stats.gui"),
            "screen Stats {\n  hp_bar {\n    rect = {tx: 13, ty: 3, tw: 6, th: 1}\n    current = \"{hp}\"\n    max = \"{max_hp}\"\n  }\n}",
        )
        .unwrap();

        let report = compile_dirs(&[dir.as_path()], None);
        assert_eq!(
            report.diagnostics.len(),
            0,
            "prelude + screen should compile without diagnostics: {:?}",
            report.diagnostics
        );
        assert_eq!(
            report.ui_layouts.len(),
            1,
            "only the screen yields a layout"
        );
        assert_eq!(report.ui_layouts[0].0, "Stats");
        cleanup(&dir);
    }

    // ═══════════════════════════════════════════════════════════════════════
    // compile_files tests (1)
    // ═══════════════════════════════════════════════════════════════════════

    #[test]
    fn test_compile_files_matches_compile_dirs() {
        let dir = tmp_dir("compile_files_equiv");
        fs::write(
            dir.join("intro.scene"),
            "\
game_scene Intro {
  @storyline(\"prof_ask\") {
    @trigger(map = \"ProfLab\", npc = \"Prof\")
    @speaker(\"Prof\") { \"Hello!\" }
  }
}",
        )
        .unwrap();
        fs::write(
            dir.join("menu.gui"),
            "screen MainMenu {\n  panel {\n    text(\"Hello\") {}\n  }\n}",
        )
        .unwrap();

        let disk_report = compile_dirs(&[dir.as_path()], None);

        let files: Vec<(String, String, String)> = vec![
            (
                "scene".to_string(),
                dir.join("intro.scene").to_string_lossy().into_owned(),
                fs::read_to_string(dir.join("intro.scene")).unwrap(),
            ),
            (
                "gui".to_string(),
                dir.join("menu.gui").to_string_lossy().into_owned(),
                fs::read_to_string(dir.join("menu.gui")).unwrap(),
            ),
        ];
        let mem_report = compile_files(&files, None);

        assert_eq!(mem_report.scenes, disk_report.scenes);
        assert_eq!(mem_report.ui_layouts, disk_report.ui_layouts);
        assert_eq!(mem_report.files, disk_report.files);
        assert_eq!(mem_report.diagnostics, disk_report.diagnostics);
        assert_eq!(mem_report.routes.len(), disk_report.routes.len());
        cleanup(&dir);
    }

    #[test]
    fn test_rejects_async_storyline_call_in_synchronous_expression() {
        let bad_files = vec![(
            "scene".to_string(),
            "bad.scene".to_string(),
            "\
game_scene Bad {
  @storyline(\"helper\") {
    @speaker(\"NPC\") { \"Hi!\" }
  }
  @storyline(\"main\") {
    @if (helper()) {
      @speaker(\"NPC\") { \"Nope\" }
    }
  }
}"
            .to_string(),
        )];
        let bad_report = compile_files(&bad_files, None);
        assert!(
            !bad_report.diagnostics.is_empty()
                && bad_report.diagnostics[0].contains("storyline 'helper' is async"),
            "expected async storyline in @if diagnostic, got: {:?}",
            bad_report.diagnostics
        );
    }

    #[test]
    fn test_compile_scene_to_js_resolves_sibling_storylines_and_validates_sync_calls() {
        let valid = "\
game_scene Subroutines {
  @load {
    helper()
  }
  @storyline(\"helper\") {
    @speaker(\"Guide\") { \"Helper ran!\" }
  }
  @storyline(\"main\") {
    helper()
  }
}";
        let js = compile_scene_to_js(valid, "Subroutines.scene")
            .expect("valid single-scene sibling storyline call should compile");
        assert!(
            js.contains("await storyline_helper();"),
            "compile_scene_to_js must emit `await storyline_helper();`, got:\n{js}"
        );
        assert!(
            !js.contains("game[\"helper\"]") && !js.contains("game.helper"),
            "compile_scene_to_js must not emit host method call for sibling storyline:\n{js}"
        );

        // Local or module variables named `storyline_<callee>` or `choice` must
        // preserve their exact authored variable names (so `@run` raw JS blocks
        // see the authored bindings) while mangling only the colliding generated
        // function/choice identifiers!
        let shadow_src = "\
game_scene NoShadow {
  @variables {
    choice = 5
    storyline_shared = 10
  }
  @storyline(\"shared\") {
    setFlag(\"SHARED_RAN\")
  }
  @storyline(\"help\") {
    setFlag(\"HELP_RAN\")
  }
  @storyline(\"main\") {
    storyline_help = 1
    @run {
      choice = choice + 2;
      storyline_help = storyline_help + 3;
    }
    help()
    shared()
    @choice {
      @option(\"Pick\") {
        @say(\"\") { \"{choice}:{storyline_help}:{storyline_shared}\" }
      }
    }
  }
}";
        let shadow_js =
            compile_scene_to_js(shadow_src, "NoShadow.scene").expect("shadow scene compiles");
        assert!(
            shadow_js.contains("let choice = 5;")
                && shadow_js.contains("let storyline_shared = 10;")
                && shadow_js.contains("let storyline_help = 1;")
                && shadow_js.contains("async function $fn_storyline_help()")
                && shadow_js.contains("export { $fn_storyline_help as storyline_help };")
                && shadow_js.contains("await $fn_storyline_help();")
                && shadow_js.contains("await $fn_storyline_shared();")
                && shadow_js.contains("const $choice = await game.showChoice("),
            "authored variable bindings must stay intact while colliding generated bindings are mangled:\n{shadow_js}"
        );

        let invalid_sync = "\
game_scene BadSingle {
  @storyline(\"helper\") {
    @speaker(\"Guide\") { \"Hi\" }
  }
  @storyline(\"main\") {
    @if (helper()) {
      @speaker(\"Guide\") { \"Nope\" }
    }
  }
}";
        let err = compile_scene_to_js(invalid_sync, "BadSingle.scene")
            .expect_err("compile_scene_to_js must reject async storyline call inside @if");
        assert!(
            err.contains("storyline 'helper' is async"),
            "unexpected diagnostic: {err}"
        );
    }

    #[test]
    fn imported_storyline_retains_subroutine_body_without_duplicating_trigger_routes() {
        let shared = r#"
game_scene SharedLib {
  @variables {
    owner = "SharedLib"
  }
  @storyline("trap_tile") {
    @trigger(map = "Arena", coords = [2, 3])
    @say("") { "{owner}" }
  }
  @storyline("helper_fn") {
    setFlag("HELPER_RAN")
  }
}
"#;
        let importer = r#"
@import "shared.scene"
game_scene ArenaImporter {
  @variables {
    owner = "ArenaImporter"
  }
  @storyline("local_entry") {
    @trigger(map = "Arena", on_enter = true)
    helper_fn()
  }
}
"#;
        let files = vec![
            (
                "scene".to_string(),
                "maps/Arena/a_importer.scene".to_string(),
                importer.to_string(),
            ),
            (
                "scene".to_string(),
                "maps/Arena/shared.scene".to_string(),
                shared.to_string(),
            ),
        ];
        let mut ast_scenes = Vec::new();
        let report = compile_files_with_scene_asts(&files, None, |s| ast_scenes.push(s));
        assert!(
            report.diagnostics.is_empty(),
            "unexpected diagnostics: {:?}",
            report.diagnostics
        );
        // `trap_tile` route MUST only be owned by `SharedLib`, never duplicated under `ArenaImporter`!
        let trap_routes: Vec<_> = report
            .routes
            .iter()
            .filter(|r| r.storyline == "trap_tile")
            .collect();
        assert_eq!(trap_routes.len(), 1, "routes: {:?}", report.routes);
        assert_eq!(trap_routes[0].scene.as_deref(), Some("SharedLib"));

        // Meanwhile `ArenaImporter` still compiles `helper_fn` for subroutine calls,
        // and its AST carries zero triggers on imported storylines.
        let (_, importer_js, _) = report
            .scenes
            .iter()
            .find(|(name, _, _)| name == "ArenaImporter")
            .expect("ArenaImporter compiled");
        assert!(importer_js.contains("storyline_helper_fn"));
        let importer_ast = ast_scenes
            .iter()
            .find(|s| s.name == "ArenaImporter")
            .expect("ArenaImporter AST");
        let imported_trap = importer_ast
            .storylines
            .iter()
            .find(|s| s.name == "trap_tile")
            .expect("imported storyline body retained");
        assert!(imported_trap.triggers.is_empty());
    }

    #[test]
    fn import_resolution_is_strictly_relative_and_never_steals_other_dirs_common_scene() {
        let town_common = r#"
game_scene TownCommon {
  @storyline("town_helper") { setFlag("TOWN") }
}
"#;
        let forest_common = r#"
game_scene ForestCommon {
  @storyline("forest_helper") { setFlag("FOREST") }
}
"#;
        // `maps/Cave/script.scene` asks for sibling `"common.scene"`, which does NOT exist
        // under `maps/Cave/`. It must fail deterministically rather than grabbing `Town` or `Forest`!
        let cave_missing = r#"
@import "common.scene"
game_scene Cave {
  @storyline("enter") { town_helper() }
}
"#;
        let files = vec![
            (
                "scene".to_string(),
                "maps/Town/common.scene".to_string(),
                town_common.to_string(),
            ),
            (
                "scene".to_string(),
                "maps/Forest/common.scene".to_string(),
                forest_common.to_string(),
            ),
            (
                "scene".to_string(),
                "maps/Cave/script.scene".to_string(),
                cave_missing.to_string(),
            ),
        ];
        let report = compile_files(&files, None);
        assert_eq!(report.diagnostics.len(), 1, "{:?}", report.diagnostics);
        assert!(
            report.diagnostics[0]
                .contains("@import \"common.scene\" not found (from maps/Cave/script.scene)"),
            "expected missing relative import error, got: {:?}",
            report.diagnostics
        );

        // Explicit `../Forest/common.scene` resolves cleanly, while escaping above root is rejected.
        let valid_parent_rel = r#"
@import "../Forest/common.scene" // relative parent traversal
game_scene CaveValid {
  @storyline("enter") { forest_helper() }
}
"#;
        let escape_root = r#"
@import "../../../outside.scene"
game_scene CaveEscape {
  @storyline("enter") { setFlag("X") }
}
"#;
        let report2 = compile_files(
            &[
                (
                    "scene".to_string(),
                    "maps/Forest/common.scene".to_string(),
                    forest_common.to_string(),
                ),
                (
                    "scene".to_string(),
                    "maps/Cave/valid.scene".to_string(),
                    valid_parent_rel.to_string(),
                ),
                (
                    "scene".to_string(),
                    "maps/Cave/escape.scene".to_string(),
                    escape_root.to_string(),
                ),
            ],
            None,
        );
        assert!(
            report2.scenes.iter().any(|(n, _, _)| n == "CaveValid"),
            "explicit ../Forest/common.scene must compile: {:?}",
            report2.diagnostics
        );
        assert_eq!(report2.diagnostics.len(), 1, "{:?}", report2.diagnostics);
        assert!(report2.diagnostics[0].contains("../../../outside.scene"));
    }

    #[test]
    fn diamond_imports_deduplicate_shared_variables_and_storylines_while_detecting_conflicts() {
        let common = r#"
game_scene Common {
  @variables {
    greeting = "Moonlight"
  }
  @storyline("shared_bless") {
    setFlag("BLESSED")
  }
}
"#;
        let branch_a = r#"
@import "common.scene"
game_scene BranchA {
  @variables {
    tagA = "A"
  }
  @storyline("step_a") {
    shared_bless()
  }
}
"#;
        let branch_b = r#"
@import "common.scene"
game_scene BranchB {
  @variables {
    tagB = "B"
  }
  @storyline("step_b") {
    shared_bless()
  }
}
"#;
        let diamond_root = r#"
@import "a.scene"
@import "b.scene"
game_scene DiamondRoot {
  @storyline("run_both") {
    step_a()
    step_b()
    @say("") { "{greeting} {tagA}/{tagB}" }
  }
}
"#;
        let mut asts = Vec::new();
        let report = compile_files_with_scene_asts(
            &[
                (
                    "scene".to_string(),
                    "maps/Town/common.scene".to_string(),
                    common.to_string(),
                ),
                (
                    "scene".to_string(),
                    "maps/Town/a.scene".to_string(),
                    branch_a.to_string(),
                ),
                (
                    "scene".to_string(),
                    "maps/Town/b.scene".to_string(),
                    branch_b.to_string(),
                ),
                (
                    "scene".to_string(),
                    "maps/Town/main.scene".to_string(),
                    diamond_root.to_string(),
                ),
            ],
            None,
            |s| asts.push(s),
        );
        assert!(
            report.diagnostics.is_empty(),
            "diamond @import must compile without errors: {:?}",
            report.diagnostics
        );
        let (_, root_js, _) = report
            .scenes
            .iter()
            .find(|(n, _, _)| n == "DiamondRoot")
            .expect("DiamondRoot compiled");
        assert_eq!(
            root_js.matches("let greeting =").count(),
            1,
            "shared diamond variable must be emitted once in JS:\n{root_js}"
        );
        assert_eq!(
            root_js
                .matches("async function storyline_shared_bless")
                .count(),
            1,
            "shared diamond storyline must be emitted once in JS:\n{root_js}"
        );
        let root_ast = asts
            .iter()
            .find(|s| s.name == "DiamondRoot")
            .expect("DiamondRoot AST");
        assert_eq!(
            root_ast
                .variables
                .as_ref()
                .unwrap()
                .decls
                .iter()
                .filter(|d| d.name == "greeting")
                .count(),
            1
        );
        assert_eq!(
            root_ast
                .storylines
                .iter()
                .filter(|s| s.name == "shared_bless")
                .count(),
            1
        );

        // Conflicting variable names across two distinct imported files must fail compilation.
        let conflict_b_var = r#"
game_scene ConflictB {
  @variables {
    tagA = "conflicting"
  }
}
"#;
        let var_conflict_report = compile_files(
            &[
                (
                    "scene".to_string(),
                    "maps/Town/common.scene".to_string(),
                    common.to_string(),
                ),
                (
                    "scene".to_string(),
                    "maps/Town/a.scene".to_string(),
                    branch_a.to_string(),
                ),
                (
                    "scene".to_string(),
                    "maps/Town/b.scene".to_string(),
                    conflict_b_var.to_string(),
                ),
                (
                    "scene".to_string(),
                    "maps/Town/main.scene".to_string(),
                    "@import \"a.scene\"\n@import \"b.scene\"\ngame_scene Root { @storyline(\"s\") { setFlag(\"X\") } }\n"
                        .to_string(),
                ),
            ],
            None,
        );
        assert!(
            var_conflict_report
                .diagnostics
                .iter()
                .any(|d| d.contains("conflicting @import variable 'tagA'")),
            "expected variable conflict diagnostic, got: {:?}",
            var_conflict_report.diagnostics
        );

        // Conflicting storyline names across two distinct imported files must also fail compilation.
        let conflict_b_story = r#"
game_scene ConflictBStory {
  @storyline("step_a") {
    setFlag("CONFLICT")
  }
}
"#;
        let story_conflict_report = compile_files(
            &[
                (
                    "scene".to_string(),
                    "maps/Town/common.scene".to_string(),
                    common.to_string(),
                ),
                (
                    "scene".to_string(),
                    "maps/Town/a.scene".to_string(),
                    branch_a.to_string(),
                ),
                (
                    "scene".to_string(),
                    "maps/Town/b.scene".to_string(),
                    conflict_b_story.to_string(),
                ),
                (
                    "scene".to_string(),
                    "maps/Town/main.scene".to_string(),
                    "@import \"a.scene\"\n@import \"b.scene\"\ngame_scene Root { @storyline(\"s\") { step_a() } }\n"
                        .to_string(),
                ),
            ],
            None,
        );
        assert!(
            story_conflict_report
                .diagnostics
                .iter()
                .any(|d| d.contains("conflicting @import storyline 'step_a'")),
            "expected storyline conflict diagnostic, got: {:?}",
            story_conflict_report.diagnostics
        );
        assert!(
            report.imported_storylines.contains(&(
                "DiamondRoot".to_string(),
                "shared_bless".to_string(),
                "Common".to_string()
            )),
            "imported_storylines must preserve original declaring scene provenance: {:?}",
            report.imported_storylines
        );
    }

    #[test]
    fn commented_and_string_literal_imports_are_ignored_while_preserving_line_numbers() {
        let helper = r#"
game_scene Helper {
  @storyline("real_helper") { setFlag("REAL") }
}
"#;
        let main_with_comments = r#"/*
@import "nonexistent_in_block_comment.scene"
*/
// @import "nonexistent_in_line_comment.scene"
/* inline comment */ @import "helper.scene" // trailing comment

game_scene CommentedImports {
  @storyline("entry") {
    real_helper()
    @say("Guide") {
      "@import \"nonexistent_in_string.scene\""
    }
  }
}
"#;
        let report = compile_files(
            &[
                (
                    "scene".to_string(),
                    "maps/Town/helper.scene".to_string(),
                    helper.to_string(),
                ),
                (
                    "scene".to_string(),
                    "maps/Town/script.scene".to_string(),
                    main_with_comments.to_string(),
                ),
            ],
            None,
        );
        assert!(
            report.diagnostics.is_empty(),
            "commented-out and string-literal @import lines must be ignored: {:?}",
            report.diagnostics
        );
        assert!(report
            .scenes
            .iter()
            .any(|(n, _, _)| n == "CommentedImports"));
    }

    #[test]
    fn draft_compile_scene_to_js_resolves_imports_from_memory_sources_and_vertical_slice_disk() {
        // 1. In-memory WASM/editor path (`compile_scene_to_js_with_sources`):
        let sources = vec![(
            "data/maps/Hometown/common.scene".to_string(),
            "game_scene Common {\n  @storyline(\"shared_inn\") { heal() }\n}\n".to_string(),
        )];
        let draft = "@import \"common.scene\"\ngame_scene Hometown {\n  @storyline(\"rest\") { shared_inn() }\n}\n";
        let js =
            compile_scene_to_js_with_sources(draft, "data/maps/Hometown/script.scene", &sources)
                .expect("compile_scene_to_js_with_sources must resolve @import");
        assert!(js.contains("storyline_shared_inn"));
        assert!(js.contains("await storyline_shared_inn()"));

        // 2. Disk single-file draft path (`compile_scene_to_js` / `scene_check` on vertical-slice):
        let vs_hometown = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/vertical-slice/data/maps/Hometown/script.scene");
        let vs_src =
            fs::read_to_string(&vs_hometown).expect("read vertical-slice Hometown/script.scene");
        let vs_js = compile_scene_to_js(&vs_src, &vs_hometown.to_string_lossy()).expect(
            "compile_scene_to_js must compile vertical-slice Hometown/script.scene with @import",
        );
        assert!(vs_js.contains("storyline_shared_inn"));

        // 3. Public single-file `compile_dsl_file` API also resolves `@import` on disk
        //    AND rejects `..` traversals escaping the enclosing project root!
        let single_out = tmp_dir("single_compile_dsl_file_imports");
        let single_compiled = compile_dsl_file(
            "scene",
            &vs_src,
            &vs_hometown.to_string_lossy(),
            &single_out,
        )
        .expect("compile_dsl_file must compile vertical-slice Hometown/script.scene with @import");
        match single_compiled {
            CompileOutput::Scene {
                name,
                js,
                imported_storylines,
                ..
            } => {
                assert_eq!(name, "Hometown");
                assert!(js.contains("storyline_shared_inn"));
                assert!(!imported_storylines.is_empty());
                assert!(single_out.join("Hometown.js").is_file());
            }
            other => panic!("expected Scene output, got {other:?}"),
        }
        let escape_src =
            "@import \"../../../../vertical-slice/data/maps/Hometown/common.scene\"\ngame_scene Esc {\n  @storylines { shared_inn() }\n}\n";
        let escape_err = compile_dsl_file(
            "scene",
            escape_src,
            &vs_hometown.to_string_lossy(),
            &single_out,
        )
        .expect_err("compile_dsl_file must reject @import traversing above project root");
        assert!(escape_err.contains("not found"), "got: {escape_err}");
        cleanup(&single_out);
    }

    #[test]
    fn theme_and_style_files_compile_with_trailing_comments_and_trailing_newlines() {
        for (ext, body) in [
            (
                "theme",
                "@theme default {\n  bg_color = \"#10141c\"\n}\n// trailing theme comment without final newline",
            ),
            (
                "theme",
                "@theme default {\n  bg_color = \"#10141c\"\n}\n// trailing theme comment with final newline\n",
            ),
            (
                "style",
                "@style card {\n  padding = 6\n}\n// trailing style comment without final newline",
            ),
            (
                "style",
                "@style card {\n  padding = 6\n}\n\n",
            ),
        ] {
            let report = compile_files(
                &[(
                    ext.to_string(),
                    format!("assets/ui/test.{ext}"),
                    body.to_string(),
                )],
                None,
            );
            assert!(
                report.diagnostics.is_empty(),
                ".{ext} with trailing comment/newline must compile cleanly, got: {:?}",
                report.diagnostics
            );
        }
    }

    #[test]
    fn disk_draft_compile_restricts_imports_to_manifest_configured_dsl_roots() {
        let dir = std::env::temp_dir().join(format!(
            "dotzuki_dsl_roots_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(dir.join("assets/scenes")).unwrap();
        fs::create_dir_all(dir.join("data/maps/Town")).unwrap();
        fs::create_dir_all(dir.join("scratch")).unwrap();

        fs::write(
            dir.join(".dotzuki-editor.json"),
            r#"{
              "name": "ImportRootsTest",
              "dataRoot": "data",
              "activities": [
                { "id": "story", "type": "story", "enabled": true, "config": { "scenesDir": "maps" } }
              ],
              "game": { "scenesDir": "assets/scenes" }
            }"#,
        )
        .unwrap();
        fs::write(
            dir.join("assets/scenes/shared.scene"),
            "game_scene Shared {\n  @storyline(\"from_shared\") { heal() }\n}\n",
        )
        .unwrap();
        fs::write(
            dir.join("scratch/untracked.scene"),
            "game_scene Untracked {\n  @storyline(\"from_scratch\") { heal() }\n}\n",
        )
        .unwrap();

        let target = dir.join("data/maps/Town/script.scene");
        let valid_draft = "@import \"../../../assets/scenes/shared.scene\"\ngame_scene Town {\n  @storyline(\"s\") { from_shared() }\n}\n";
        let invalid_draft = "@import \"../../../scratch/untracked.scene\"\ngame_scene Town {\n  @storyline(\"s\") { from_scratch() }\n}\n";

        let ok_js = compile_scene_to_js(valid_draft, &target.to_string_lossy());
        assert!(
            ok_js.is_ok(),
            "import from configured game.scenesDir must succeed: {:?}",
            ok_js.err()
        );

        let err = compile_scene_to_js(invalid_draft, &target.to_string_lossy())
            .expect_err("import from unconfigured scratch/ directory must be rejected");
        assert!(
            err.contains("not found"),
            "expected not-found error for unconfigured scratch import, got: {err}"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn overriding_imported_variables_preserves_initializer_dependency_order_and_rejects_cycles() {
        let common = r#"game_scene Common {
  @variables {
    base = 10
    cost = base * 2
  }
}
"#;
        let importer = r#"@import "common.scene"
game_scene Shop {
  @variables {
    bonus = 5
    base = 20 + bonus
    final_price = cost + 3
  }
  @storylines {
    @if (final_price == 53) {
      @say("Clerk") { "{final_price}" }
    }
  }
}
"#;
        let sources = vec![("maps/Town/common.scene".to_string(), common.to_string())];
        let ast = compile_scene_to_ast_with_sources(importer, "maps/Town/script.scene", &sources)
            .expect("overriding imported base variable with local dependency must compile");
        let names: Vec<&str> = ast
            .variables
            .as_ref()
            .unwrap()
            .decls
            .iter()
            .map(|d| d.name.as_str())
            .collect();
        assert_eq!(
            names,
            vec!["bonus", "base", "cost", "final_price"],
            "merged @variables must respect initializer dependencies across overrides"
        );

        // Execute through the native AST interpreter to confirm `final_price` evaluates to 53!
        struct DummyHost;
        impl crate::interpreter::ScriptHost for DummyHost {
            fn call(
                &mut self,
                name: &str,
                args: &[crate::interpreter::Value],
            ) -> Result<crate::interpreter::HostCall, String> {
                if let Some(cmd) = crate::core_host::dispatch_core_async(name, args)? {
                    return Ok(crate::interpreter::HostCall::Command(cmd));
                }
                Err(format!("unexpected call {name}"))
            }
        }
        let mut interp = crate::interpreter::Interpreter::new(DummyHost);
        interp
            .load_scene_function(
                &ast.storylines[0].statements,
                &ast.variables.as_ref().unwrap().decls,
            )
            .expect("native interpreter must initialize merged variables without error");
        let cmd = interp.tick().expect("tick must succeed");
        assert_eq!(
            cmd,
            Some(dotzuki_engine_script::command::ScriptCommand::ShowText {
                text: "Clerk: 53".to_string()
            })
        );

        // Circular override (`base = cost + 1` while `cost = base * 2`) must fail compilation cleanly.
        let cyclic_importer = r#"@import "common.scene"
game_scene BadShop {
  @variables {
    base = cost + 1
  }
  @storylines {
    heal()
  }
}
"#;
        let cyc_err =
            compile_scene_to_ast_with_sources(cyclic_importer, "maps/Town/script.scene", &sources)
                .expect_err("circular @variables override must be rejected at compile time");
        assert!(
            cyc_err.contains("circular @variables"),
            "expected circular @variables diagnostic, got: {cyc_err}"
        );
    }

    #[test]
    fn transitive_import_overrides_propagate_cleanly_while_asymmetric_diamonds_still_conflict() {
        // Base `a.scene` defines `tax`, `total`, `greet`, and `untouched`.
        let scene_a = r#"game_scene BaseA {
  @variables {
    tax = 5
    total = 10 + tax
  }
  @storyline("greet") {
    @say("A") { "from A {total}" }
  }
  @storyline("untouched") {
    @say("A") { "shared untouched" }
  }
}
"#;
        // Intermediate `b.scene` imports `a.scene` and overrides BOTH `tax` and `greet`.
        let scene_b = r#"@import "a.scene"
game_scene MidB {
  @variables {
    tax = 2
  }
  @storyline("greet") {
    @say("B") { "from B {total}" }
  }
}
"#;
        // Pass-through `raw.scene` imports `a.scene` without overriding `greet` or `tax`.
        let scene_raw = r#"@import "a.scene"
game_scene RawPass {
  @storyline("extra") {
    heal()
  }
}
"#;
        // Leaf `c.scene` imports ONLY `b.scene`: must inherit `B`'s overridden `tax = 2`
        // (`total == 12`) and `B`'s overridden `greet`, plus `A`'s `untouched`, with zero conflict!
        let scene_c = r#"@import "b.scene"
game_scene LeafC {
  @storyline("entry") {
    greet()
    untouched()
  }
}
"#;
        // Diamond `e.scene` imports BOTH `b.scene` and `c.scene`: both branches carry `B`'s
        // effective `tax`/`greet` origin and `A`'s `untouched` origin, so diamond dedup succeeds!
        let scene_e = r#"@import "b.scene"
@import "c.scene"
game_scene DiamondE {
  @storyline("run_e") {
    greet()
  }
}
"#;
        // Asymmetric diamond `d.scene` imports BOTH `b.scene` (overrode `greet`) and `raw.scene`
        // (kept `A`'s `greet`) without locally overriding `greet`: MUST report a conflict!
        let scene_d_story_conflict = r#"@import "b.scene"
@import "raw.scene"
game_scene ConflictD {
  @variables {
    tax = 9
  }
  @storyline("run_d") {
    greet()
  }
}
"#;
        let scene_d_var_conflict = r#"@import "b.scene"
@import "raw.scene"
game_scene VarConflictD {
  @storyline("greet") {
    @say("D") { "resolved greet" }
  }
}
"#;

        let sources = vec![
            ("scenes/a.scene".to_string(), scene_a.to_string()),
            ("scenes/b.scene".to_string(), scene_b.to_string()),
            ("scenes/raw.scene".to_string(), scene_raw.to_string()),
            ("scenes/c.scene".to_string(), scene_c.to_string()),
        ];

        let ast_c = compile_scene_to_ast_with_sources(scene_c, "scenes/c.scene", &sources)
            .expect("C -> B -> A transitive override must compile without conflict");
        let ast_e = compile_scene_to_ast_with_sources(scene_e, "scenes/e.scene", &sources)
            .expect("diamond rooted at overriding scene B must deduplicate cleanly");
        assert!(
            ast_e.storylines.iter().any(|s| s.name == "greet"),
            "DiamondE must inherit overridden greet storyline"
        );

        // Execute `LeafC::entry` in the native AST interpreter to confirm `B`'s `greet`
        // body AND `B`'s `tax = 2` (`total = 12`) are what actually run!
        struct DummyHost;
        impl crate::interpreter::ScriptHost for DummyHost {
            fn call(
                &mut self,
                name: &str,
                args: &[crate::interpreter::Value],
            ) -> Result<crate::interpreter::HostCall, String> {
                if let Some(cmd) = crate::core_host::dispatch_core_async(name, args)? {
                    return Ok(crate::interpreter::HostCall::Command(cmd));
                }
                Err(format!("unexpected call {name}"))
            }
        }
        let mut interp = crate::interpreter::Interpreter::new(DummyHost);
        for st in &ast_c.storylines {
            interp.register_function(st.name.clone(), st.statements.clone());
        }
        let entry_body = &ast_c
            .storylines
            .iter()
            .find(|s| s.name == "entry")
            .unwrap()
            .statements;
        interp
            .load_scene_function(entry_body, &ast_c.variables.as_ref().unwrap().decls)
            .expect("LeafC variables must initialize cleanly");
        let first_cmd = interp.tick().expect("first tick must succeed");
        assert_eq!(
            first_cmd,
            Some(dotzuki_engine_script::command::ScriptCommand::ShowText {
                text: "B: from B 12".to_string()
            }),
            "LeafC must execute MidB's overridden greet storyline with total = 12"
        );

        // Also verify batch `compile_files` records provenance (`declaring_scene == "MidB"` for `greet`,
        // `"BaseA"` for `untouched`) and rejects asymmetric diamonds!
        let batch_ok = compile_files(
            &[
                ("scene".into(), "scenes/a.scene".into(), scene_a.into()),
                ("scene".into(), "scenes/b.scene".into(), scene_b.into()),
                ("scene".into(), "scenes/c.scene".into(), scene_c.into()),
            ],
            None,
        );
        assert!(
            batch_ok.diagnostics.is_empty(),
            "compile_files on C -> B -> A must have zero diagnostics: {:?}",
            batch_ok.diagnostics
        );
        assert!(
            batch_ok
                .imported_storylines
                .contains(&("LeafC".into(), "greet".into(), "MidB".into())),
            "LeafC::greet provenance must point to overriding scene MidB, got: {:?}",
            batch_ok.imported_storylines
        );
        assert!(
            batch_ok.imported_storylines.contains(&(
                "LeafC".into(),
                "untouched".into(),
                "BaseA".into()
            )),
            "LeafC::untouched provenance must point to BaseA, got: {:?}",
            batch_ok.imported_storylines
        );

        let err_story =
            compile_scene_to_ast_with_sources(scene_d_story_conflict, "scenes/d.scene", &sources)
                .expect_err(
                    "asymmetric storyline diamond (B overrode greet, RawPass kept A) must conflict",
                );
        assert!(
            err_story.contains("conflicting @import storyline 'greet'"),
            "expected conflicting @import storyline 'greet', got: {err_story}"
        );

        let err_var =
            compile_scene_to_ast_with_sources(scene_d_var_conflict, "scenes/d_var.scene", &sources)
                .expect_err(
                    "asymmetric variable diamond (B overrode tax, RawPass kept A) must conflict",
                );
        assert!(
            err_var.contains("conflicting @import variable 'tax'"),
            "expected conflicting @import variable 'tax', got: {err_var}"
        );
    }

    #[test]
    fn imported_scenes_emit_embedded_ui_theme_style_atlas_assets_and_reject_singleton_var_self_refs(
    ) {
        let out_dir = tmp_dir("import_scene_assets_and_singleton_var");

        // 1. Single-variable merged self-reference (`score = score + 1` overriding imported `score = 1`)
        //    must fail compilation with the circular `@variables` diagnostic!
        let single_base = "game_scene SingleBase {\n  @variables {\n    score = 1\n  }\n}\n";
        let single_override = "@import \"single_base.scene\"\ngame_scene SingleChild {\n  @variables {\n    score = score + 1\n  }\n  @storylines {\n    heal()\n  }\n}\n";
        let single_err = compile_scene_to_ast_with_sources(
            single_override,
            "scenes/child.scene",
            &[(
                "scenes/single_base.scene".to_string(),
                single_base.to_string(),
            )],
        )
        .expect_err("singleton self-referencing @variables override must be rejected");
        assert!(
            single_err.contains("circular @variables initializer dependency involving 'score'"),
            "expected circular @variables diagnostic for singleton override, got: {single_err}"
        );

        // 2. Scene with real `@import` (plus custom component prelude, `ui`, `@theme`, `@style`, `@atlas`)
        //    AND a sibling scene with `// @import` in a comment MUST both emit all embedded asset files!
        let components_gui =
            "component hp_bar {\n  current: expr required\n  max: expr required\n}\n";
        let shared_scene =
            "game_scene SharedLib {\n  @storyline(\"shared_ping\") {\n    heal()\n  }\n}\n";
        let rich_importing_scene = r##"@import "shared.scene"
game_scene RichHub {
  @theme hub_dark {
    bg_color = "#112233"
  }
  @style card {
    padding = 4
  }
  @atlas "icons" {
    source = "gfx/icons.png"
    regions = {
      star = [0, 0, 16, 16]
    }
  }
  ui {
    hp_bar {
      rect = {tx: 0, ty: 0, tw: 6, th: 1}
      current = "10"
      max = "20"
    }
  }
  @storyline("enter") {
    shared_ping()
  }
}
"##;
        let commented_import_scene = r##"// Note: no top-level @import directive here
game_scene CommentedScene {
  @style badge {
    padding = 2
  }
  ui {
    hp_bar {
      rect = {tx: 1, ty: 1, tw: 4, th: 1}
      current = "5"
      max = "10"
    }
  }
  @storylines {
    heal()
  }
}
"##;
        let report = compile_files(
            &[
                (
                    "gui".into(),
                    "ui/components.gui".into(),
                    components_gui.into(),
                ),
                (
                    "scene".into(),
                    "scenes/shared.scene".into(),
                    shared_scene.into(),
                ),
                (
                    "scene".into(),
                    "scenes/hub.scene".into(),
                    rich_importing_scene.into(),
                ),
                (
                    "scene".into(),
                    "scenes/commented.scene".into(),
                    commented_import_scene.into(),
                ),
            ],
            Some(&out_dir),
        );
        assert!(
            report.diagnostics.is_empty(),
            "compiling rich importing scene with component prelude must have zero diagnostics: {:?}",
            report.diagnostics
        );
        for expected in [
            "RichHub.js",
            "RichHub_ui.json",
            "RichHub_theme_0.json",
            "RichHub_styles.json",
            "RichHub_atlas_0.json",
            "CommentedScene.js",
            "CommentedScene_ui.json",
            "CommentedScene_styles.json",
        ] {
            assert!(
                out_dir.join(expected).is_file(),
                "expected generated artifact {} in {}",
                expected,
                out_dir.display()
            );
        }

        cleanup(&out_dir);
    }

    #[test]
    fn disk_import_cache_reads_only_referenced_imports_once_across_batch() {
        let proj = tmp_dir("disk_import_cache_batch_o_n");
        fs::create_dir_all(proj.join("assets/scenes")).unwrap();
        fs::create_dir_all(proj.join("data/maps/shared")).unwrap();
        fs::write(
            proj.join(".dotzuki-editor.json"),
            r#"{
              "name": "BatchImportPerf",
              "dataRoot": "data",
              "activities": [
                { "id": "story", "type": "story", "enabled": true, "config": { "scenesDir": "maps" } }
              ],
              "game": { "scenesDir": "assets/scenes" }
            }"#,
        )
        .unwrap();

        // Write 20 unreferenced `.scene` files under `assets/scenes` (including broken syntax
        // to prove unreferenced sibling scenes are never scanned or parsed!).
        for i in 0..20 {
            fs::write(
                proj.join(format!("assets/scenes/unreferenced_{i:02}.scene")),
                "@@@ UNREFERENCED BROKEN SCENE THAT MUST NOT BE READ @@@",
            )
            .unwrap();
        }

        fs::write(
            proj.join("data/maps/shared/leaf.scene"),
            "game_scene Leaf {\n  @storyline(\"leaf_fn\") { heal() }\n}\n",
        )
        .unwrap();
        fs::write(
            proj.join("data/maps/shared/common.scene"),
            "@import \"leaf.scene\"\ngame_scene Common {\n  @storyline(\"common_fn\") { leaf_fn() }\n}\n",
        )
        .unwrap();

        let mut map_paths = Vec::new();
        for i in 0..25 {
            let map_dir = proj.join(format!("data/maps/Map{i:02}"));
            fs::create_dir_all(&map_dir).unwrap();
            let src = format!(
                "@import \"../shared/common.scene\"\ngame_scene Map{i:02} {{\n  @storylines {{ common_fn() }}\n}}\n"
            );
            let p = map_dir.join("script.scene");
            fs::write(&p, &src).unwrap();
            map_paths.push((p, src));
        }

        let mut cache = DiskImportCache::default();
        for (p, src) in &map_paths {
            let (scene, deps) =
                compile_scene_to_ast_with_disk_cache(src, &p.to_string_lossy(), None, &mut cache)
                    .expect("map importing shared chain must compile");
            assert_eq!(deps.len(), 2, "must record common.scene and leaf.scene");
            assert!(scene.storylines.iter().any(|s| s.name == "common_fn"));
            assert!(scene.storylines.iter().any(|s| s.name == "leaf_fn"));
        }
        assert_eq!(
            cache.disk_reads, 2,
            "25 importing scenes sharing common.scene -> leaf.scene must read those 2 files once total, got {}",
            cache.disk_reads
        );

        cleanup(&proj);
    }
}
