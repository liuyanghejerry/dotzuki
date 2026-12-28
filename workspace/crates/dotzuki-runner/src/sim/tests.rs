#[cfg(test)]
mod tests {
    use super::*;
    use crate::vfs::MemoryFiles;
    use std::sync::Arc;

    fn tileset_png_bytes() -> Vec<u8> {
        let mut img = image::RgbaImage::new(32, 16);
        for (x, y, px) in img.enumerate_pixels_mut() {
            *px = if x < 16 {
                image::Rgba([0x4c, 0xa6, 0x52, 0xff])
            } else {
                image::Rgba([0x8a, 0x64, (y as u8) * 8 + 0x38, 0xff])
            };
        }
        let mut cur = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut cur, image::ImageFormat::Png)
            .unwrap();
        cur.into_inner()
    }

    fn build_sim_project(
        enemy_hp: u32,
        enemy_atk: u32,
        hero_skills: serde_json::Value,
    ) -> LoadedProject {
        let manifest = serde_json::json!({
            "name": "SimTest",
            "dataRoot": "./data",
            "activities": [
                { "id": "maps", "type": "map", "config": { "mapsDir": "maps" } },
                { "id": "story", "type": "story", "config": { "scenesDir": "maps" } },
                { "id": "data", "type": "data", "config": {
                    "tables": [
                        { "id": "heroes", "dir": "heroes", "fields": ["name", "hp", "mp", "atk", "def", "spd", "element", "skills"] },
                        { "id": "monsters", "dir": "monsters", "fields": ["name", "hp", "mp", "atk", "def", "spd", "element", "skills"] },
                        { "id": "encounters", "dir": "encounters", "fields": ["name", "enemies", "trainer", "money"] },
                        { "id": "spells", "dir": "spells", "fields": ["name", "type", "element", "power", "mpCost", "accuracy"] },
                        { "id": "items", "dir": "items", "fields": ["name", "healHp", "price"] }
                    ]
                }}
            ],
            "game": { "entryMap": "Town", "scenesDir": "assets/scenes" },
            "battle": {
                "party": { "table": "heroes" },
                "enemies": { "table": "monsters" },
                "encounters": { "table": "encounters" },
                "skills": { "table": "spells" },
                "resource": "mp",
                "rules": "data/rules.ron",
                "items": { "table": "items", "healField": "healHp", "starting": { "potion": 2 } },
                "levels": { "growth": 0.10 }
            }
        });

        let rules_ron = r#"Ruleset(
            stats: ["hp", "attack", "defense", "speed"],
            types: ["Fire", "Ice", "None"],
            resources: ["mp"],
            type_chart: [
                ( atk: "Fire", def: "Ice", mult: [2, 1] ),
            ],
            effects: [
                Effect(id: "venom-sting", kind: Move, power: 20, accuracy: 100, type: "None", hooks: [
                    Hook(on: "DamagingHit", chance: [100, 100], do: [
                        InflictStatus(status: "poison", target: Target),
                    ]),
                ]),
                Effect(id: "poison", kind: Status, hooks: [
                    Hook(on: "Residual", do: [
                        DamageFraction(num: 1, den: 8, of: MaxHp, target: Target),
                    ]),
                ]),
            ],
        )"#;

        let tmx = serde_json::json!({
            "width": 6, "height": 6, "tilewidth": 16, "tileheight": 16,
            "layers": [
                { "name": "ground", "width": 6, "height": 6, "data": vec![1; 36] },
                { "name": "collision", "width": 6, "height": 6, "data": vec![0; 36] }
            ]
        });

        let town_scene = "game_scene Town {\n    @storyline(\"intro\") {\n        @trigger(map = \"Town\", on_enter = true)\n        @speaker(\"Guide\") {\n            \"Welcome to SimTest!\"\n        }\n        @command(\"setFlag\", \"BOOTED_TOWN\")\n    }\n}\n";

        let files = HashMap::from([
            (
                ".dotzuki-editor.json".to_string(),
                serde_json::to_vec_pretty(&manifest).unwrap(),
            ),
            ("data/rules.ron".to_string(), rules_ron.as_bytes().to_vec()),
            (
                "data/heroes/aria.json".to_string(),
                serde_json::to_vec(&serde_json::json!({
                    "id": "aria", "name": "Aria",
                    "hp": 100, "mp": 24, "atk": 22, "def": 14, "spd": 15,
                    "element": "Fire", "skills": hero_skills
                }))
                .unwrap(),
            ),
            (
                "data/monsters/golem.json".to_string(),
                serde_json::to_vec(&serde_json::json!({
                    "id": "golem", "name": "Ice Golem",
                    "hp": enemy_hp, "mp": 0, "atk": enemy_atk, "def": 10, "spd": 8,
                    "element": "Ice", "skills": ["tackle"]
                }))
                .unwrap(),
            ),
            (
                "data/encounters/boss-pack.json".to_string(),
                serde_json::to_vec(&serde_json::json!({
                    "id": "boss-pack", "name": "Boss Pack",
                    "enemies": ["golem"], "trainer": true, "money": 50
                }))
                .unwrap(),
            ),
            (
                "data/spells/slash.json".to_string(),
                serde_json::to_vec(&serde_json::json!({
                    "id": "slash", "name": "Slash", "type": "Attack",
                    "element": "None", "power": 35, "mpCost": 0, "accuracy": 100
                }))
                .unwrap(),
            ),
            (
                "data/spells/fire-bolt.json".to_string(),
                serde_json::to_vec(&serde_json::json!({
                    "id": "fire-bolt", "name": "Fire Bolt", "type": "Attack",
                    "element": "Fire", "power": 50, "mpCost": 8, "accuracy": 100
                }))
                .unwrap(),
            ),
            (
                "data/spells/venom-sting.json".to_string(),
                serde_json::to_vec(&serde_json::json!({
                    "id": "venom-sting", "name": "Venom Sting", "type": "Attack",
                    "element": "None", "power": 20, "mpCost": 0, "accuracy": 100
                }))
                .unwrap(),
            ),
            (
                "data/spells/tackle.json".to_string(),
                serde_json::to_vec(&serde_json::json!({
                    "id": "tackle", "name": "Tackle", "type": "Attack",
                    "element": "None", "power": 30, "mpCost": 0, "accuracy": 100
                }))
                .unwrap(),
            ),
            (
                "data/items/potion.json".to_string(),
                serde_json::to_vec(&serde_json::json!({
                    "id": "potion", "name": "Potion", "healHp": 60, "price": 20
                }))
                .unwrap(),
            ),
            (
                "data/maps/Town/map.tmx.json".to_string(),
                serde_json::to_vec(&tmx).unwrap(),
            ),
            (
                "data/maps/Town/tileset.png".to_string(),
                tileset_png_bytes(),
            ),
            (
                "data/maps/Town/script.scene".to_string(),
                town_scene.as_bytes().to_vec(),
            ),
            (
                "assets/scenes/main.scene".to_string(),
                b"game_scene Main { @storylines {} }".to_vec(),
            ),
        ]);

        LoadedProject::load_with_files(Arc::new(MemoryFiles::new(files))).expect("load sim project")
    }

    #[test]
    fn simulate_battle_is_deterministic_and_prefers_super_effective_skill() {
        let project = build_sim_project(
            90,
            14,
            serde_json::json!(["slash", "fire-bolt", "venom-sting"]),
        );
        let opts = BattleSimOptions {
            encounter_id: "boss-pack".to_string(),
            runs: 40,
            max_turns: 30,
            seed: 42,
            ..Default::default()
        };
        let r1 = simulate_battle(&project, &opts).unwrap();
        let r2 = simulate_battle(&project, &opts).unwrap();
        assert_eq!(r1.wins, r2.wins);
        assert_eq!(r1.turns_avg, r2.turns_avg);
        assert_eq!(r1.skill_usage_counts, r2.skill_usage_counts);
        assert!(r1.win_rate > 0.9, "expected high win rate: {r1:?}");
        // Fire Bolt is 2x super-effective against Ice Golem (100 eff power vs 35 Slash).
        assert!(
            r1.skill_usage_counts.get("fire-bolt").copied().unwrap_or(0) > 0,
            "AI should pick super-effective fire-bolt: {:?}",
            r1.skill_usage_counts
        );
    }

    #[test]
    fn simulate_battle_captures_ron_hook_trace_and_warns_on_overtuned_or_trivial() {
        // Force venom-sting rotation to verify RON hook trace capture.
        let project = build_sim_project(80, 10, serde_json::json!(["venom-sting"]));
        let traced = simulate_battle(
            &project,
            &BattleSimOptions {
                encounter_id: "golem".to_string(),
                runs: 10,
                skill_rotation: vec!["venom-sting".to_string()],
                ..Default::default()
            },
        )
        .unwrap();
        assert!(
            !traced.sample_trace.is_empty(),
            "expected RON hook trace events from venom-sting/poison"
        );
        assert!(
            traced
                .sample_trace
                .iter()
                .any(|t| t.op.contains("InflictStatus") || t.op.contains("DamageFraction")),
            "{:?}",
            traced.sample_trace
        );

        // Trivial 1-HP enemy -> avg TTK 1.0 warning.
        let trivial_proj = build_sim_project(1, 1, serde_json::json!(["slash"]));
        let trivial = simulate_battle(
            &trivial_proj,
            &BattleSimOptions {
                encounter_id: "golem".to_string(),
                runs: 20,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(trivial.win_rate, 1.0);
        assert!(
            trivial
                .balance_warnings
                .iter()
                .any(|w| w.contains("trivial encounter")),
            "{:?}",
            trivial.balance_warnings
        );

        // Overtuned 9999-HP / 999-ATK enemy -> 0% win rate warning.
        let overtuned_proj = build_sim_project(9999, 999, serde_json::json!(["slash"]));
        let overtuned = simulate_battle(
            &overtuned_proj,
            &BattleSimOptions {
                encounter_id: "golem".to_string(),
                runs: 20,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(overtuned.win_rate, 0.0);
        assert!(
            overtuned
                .balance_warnings
                .iter()
                .any(|w| w.contains("Win rate 0%")),
            "{:?}",
            overtuned.balance_warnings
        );
    }

    #[test]
    fn simulate_battle_detects_mp_exhaustion_stall_and_unknown_id() {
        // Hero ONLY knows fire-bolt (costs 8 MP, has 24 MP -> 3 casts) vs 5000 HP enemy.
        let project = build_sim_project(5000, 1, serde_json::json!(["fire-bolt"]));
        let report = simulate_battle(
            &project,
            &BattleSimOptions {
                encounter_id: "golem".to_string(),
                runs: 5,
                max_turns: 20,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(report.timeouts, 5);
        assert!(
            report
                .balance_warnings
                .iter()
                .any(|w| w.contains("ran out of MP")),
            "{:?}",
            report.balance_warnings
        );

        // Unknown encounter/enemy ID errors cleanly instead of silently falling back.
        let err = simulate_battle(
            &project,
            &BattleSimOptions {
                encounter_id: "no-such-boss".to_string(),
                runs: 5,
                ..Default::default()
            },
        )
        .unwrap_err();
        assert!(err.to_string().contains("no-such-boss"), "{err}");
    }

    #[test]
    fn playtest_steps_parse_and_drive_runner_with_state_and_pixels() {
        let steps =
            parse_playtest_steps("frames:10, press:A, hold:Right:16, move:Down:1, auto_advance:30")
                .unwrap();
        assert_eq!(steps.len(), 5);

        let project = build_sim_project(50, 8, serde_json::json!(["slash"]));
        let (report, png) = run_playtest_with_frame(
            project,
            &PlaytestOptions {
                steps,
                initial_flags: HashMap::from([("SEEDED_FLAG".to_string(), true)]),
                seed: Some(123),
                ..Default::default()
            },
        )
        .unwrap();

        assert!(report.frames_executed > 50);
        assert!(!png.is_empty());
        assert_eq!(&png[0..4], b"\x89PNG");
        assert!(
            report.pixel_stats.non_black_pixel_ratio > 0.1,
            "expected non-black rendered map pixels: {:?}",
            report.pixel_stats
        );
        assert!(report.pixel_stats.blank_screen_warning.is_none());
        assert_eq!(report.save_snapshot.map.as_deref(), Some("Town"));
        assert_eq!(
            report.save_snapshot.flags.get("SEEDED_FLAG"),
            Some(&true),
            "seeded flag preserved"
        );
        assert_eq!(
            report.save_snapshot.flags.get("BOOTED_TOWN"),
            Some(&true),
            "on_enter storyline advanced and set BOOTED_TOWN"
        );
        assert_eq!(report.save_snapshot.party.len(), 1);
        assert_eq!(report.save_snapshot.party[0].id, "aria");
    }

    #[test]
    fn playtest_with_seeded_state_bypasses_title_screen_and_honors_screen_size() {
        let vs_dir =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/vertical-slice");
        let project = LoadedProject::load(&vs_dir).unwrap();
        let (report, png) = run_playtest_with_frame(
            project,
            &PlaytestOptions {
                steps: parse_playtest_steps("frames:10").unwrap(),
                player_pos: Some((12, 8)),
                initial_flags: HashMap::from([("HOMETOWN_INTRO_DONE".to_string(), true)]),
                ..Default::default()
            },
        )
        .unwrap();

        assert!(!png.is_empty());
        assert_eq!(report.pixel_stats.width, 320);
        assert_eq!(report.pixel_stats.height, 240);
        assert_eq!(report.save_snapshot.map.as_deref(), Some("Hometown"));
        assert_eq!(report.save_snapshot.player.x, 12);
        assert_eq!(report.save_snapshot.player.y, 8);
        assert_eq!(
            report.save_snapshot.flags.get("HOMETOWN_INTRO_DONE"),
            Some(&true)
        );
    }

    #[test]
    fn playtest_applies_seed_vars_before_opening_and_reports_live_battle_state() {
        // Project with `titleScreen: true` whose `on_enter` storyline branches on
        // a seeded variable BEFORE suspending in a battle!
        let mut files: HashMap<String, Vec<u8>> = HashMap::new();
        files.insert(
            ".dotzuki-editor.json".into(),
            serde_json::to_vec(&serde_json::json!({
                "name": "Seed & Live Battle Sim",
                "dataRoot": "./data",
                "activities": [
                    { "id": "maps", "type": "map", "enabled": true, "config": { "mapsDir": "maps" } },
                    { "id": "scripts", "type": "script", "enabled": true, "config": { "scriptsDir": "maps" } },
                    {
                        "id": "data",
                        "type": "data",
                        "enabled": true,
                        "config": {
                            "tables": [
                                { "id": "heroes", "dir": "heroes", "fields": [] },
                                { "id": "monsters", "dir": "monsters", "fields": [] },
                                { "id": "spells", "dir": "spells", "fields": [] },
                                { "id": "items", "dir": "items", "fields": [] }
                            ]
                        }
                    }
                ],
                "game": { "entryMap": "Arena", "titleScreen": true, "screenWidth": 400, "screenHeight": 240 },
                "battle": {
                    "party": { "table": "heroes" },
                    "enemies": { "table": "monsters" },
                    "skills": { "table": "spells" },
                    "items": { "table": "items", "starting": { "antidote": 2, "potion": 2 } }
                }
            }))
            .unwrap(),
        );
        files.insert(
            "data/heroes/aria.json".into(),
            br#"{"id":"aria","name":"Aria","hp":20,"attack":12,"defense":8,"speed":15,"skills":["poke"]}"#.to_vec(),
        );
        files.insert(
            "data/heroes/bryn.json".into(),
            br#"{"id":"bryn","name":"Bryn","hp":80,"attack":14,"defense":12,"speed":10,"skills":["poke"]}"#.to_vec(),
        );
        files.insert(
            "data/monsters/boss.json".into(),
            br#"{"id":"boss","name":"Boss","hp":120,"attack":18,"defense":10,"speed":12,"skills":["smash"]}"#.to_vec(),
        );
        files.insert(
            "data/spells/poke.json".into(),
            br#"{"id":"poke","name":"Poke","type":"damage","power":15,"accuracy":100}"#.to_vec(),
        );
        files.insert(
            "data/spells/smash.json".into(),
            br#"{"id":"smash","name":"Smash","type":"damage","power":14,"accuracy":100}"#.to_vec(),
        );
        files.insert(
            "data/items/antidote.json".into(),
            br#"{"id":"antidote","name":"Antidote","cureStatus":"poison"}"#.to_vec(),
        );
        files.insert(
            "data/items/potion.json".into(),
            br#"{"id":"potion","name":"Potion","healHp":30}"#.to_vec(),
        );
        files.insert(
            "data/maps/Arena/map.tmx.json".into(),
            serde_json::to_vec(&serde_json::json!({
                "width": 4, "height": 4, "tilewidth": 16, "tileheight": 16,
                "tilesets": [{ "firstgid": 1, "name": "t", "tilewidth": 16, "tileheight": 16, "tilecount": 1, "columns": 1, "image": "tileset.png", "imagewidth": 16, "imageheight": 16 }],
                "layers": [{ "id": 1, "name": "ground", "type": "tilelayer", "width": 4, "height": 4, "visible": true, "opacity": 1.0, "data": [1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1] }]
            }))
            .unwrap(),
        );
        let mut tile_buf = Vec::new();
        image::write_buffer_with_format(
            &mut std::io::Cursor::new(&mut tile_buf),
            &vec![80u8; 16 * 16 * 4],
            16,
            16,
            image::ColorType::Rgba8,
            image::ImageFormat::Png,
        )
        .unwrap();
        files.insert("data/maps/Arena/tileset.png".into(), tile_buf);
        files.insert(
            "data/maps/Arena/script.scene".into(),
            br#"
game_scene Arena {
    @storyline("enter") {
        @trigger(map = "Arena", on_enter = true)
        @if (getFlag("SKIP_INTRO") && getNumVar("seedStage") == 2) {
            setFlag("SAW_SEED_BEFORE_OPENING")
        } @else {
            setFlag("TOOK_UNSEEDED_BRANCH")
        }
    }

    @storyline("fight") {
        @trigger(map = "Arena", coords = [2, 3])
        startBattle("boss")
    }
}
"#
            .to_vec(),
        );

        // #11: Battle simulator must pick `Potion` (not `Antidote`, which sorts first!)
        // and heal injured active `aria` in a 2-hero party!
        let mem = std::sync::Arc::new(crate::vfs::MemoryFiles::new(files));
        let sim_proj = LoadedProject::load_with_files(mem.clone()).unwrap();
        let sim_rep = simulate_battle(
            &sim_proj,
            &BattleSimOptions {
                encounter_id: "boss".into(),
                runs: 10,
                max_turns: 20,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(
            sim_rep.skill_usage_counts.contains_key("item:Potion"),
            "expected simulator to select HP-restoring Potion over Antidote: {:?}",
            sim_rep.skill_usage_counts
        );
        assert!(
            !sim_rep.skill_usage_counts.contains_key("item:Antidote"),
            "simulator must not waste Antidote for low-HP healing: {:?}",
            sim_rep.skill_usage_counts
        );

        // #8 & #9: Seeded `SKIP_INTRO=true` + `seedStage=2` must fire during
        // `on_enter` (setting `SAW_SEED_BEFORE_OPENING`), then stepping Down to
        // `(2, 3)` enters `startBattle("boss")`, takes damage on turn 1, and
        // reports live mid-battle HP (< 20) in `save_snapshot.party`!
        let play_proj = LoadedProject::load_with_files(mem).unwrap();
        let (rep, _) = run_playtest_with_frame(
            play_proj,
            &PlaytestOptions {
                steps: parse_playtest_steps("move:Down:1, auto_advance:90:8").unwrap(),
                player_pos: Some((2, 2)),
                initial_flags: HashMap::from([("SKIP_INTRO".into(), true)]),
                initial_vars: HashMap::from([("seedStage".into(), SaveVar::Number(2.0))]),
                seed: Some(7),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(rep.pixel_stats.width, 400);
        assert_eq!(rep.pixel_stats.height, 240);
        assert_eq!(
            rep.save_snapshot.flags.get("SAW_SEED_BEFORE_OPENING"),
            Some(&true)
        );
        assert!(!rep.save_snapshot.flags.contains_key("TOOK_UNSEEDED_BRANCH"));
        assert!(rep.save_snapshot.in_battle);
        assert!(
            rep.save_snapshot.party[0].hp < 20,
            "mid-battle snapshot must report live battle HP, got {:?}",
            rep.save_snapshot.party[0]
        );
    }

    #[test]
    fn simulate_battle_honors_manifest_starting_party_roster() {
        let mut files: HashMap<String, Vec<u8>> = HashMap::new();
        files.insert(
            ".dotzuki-editor.json".into(),
            serde_json::to_vec(&serde_json::json!({
                "name": "Starting Roster Sim",
                "dataRoot": "./data",
                "activities": [
                    {
                        "id": "data",
                        "type": "data",
                        "enabled": true,
                        "config": {
                            "tables": [
                                { "id": "heroes", "dir": "heroes", "fields": [] },
                                { "id": "monsters", "dir": "monsters", "fields": [] },
                                { "id": "spells", "dir": "spells", "fields": [] }
                            ]
                        }
                    }
                ],
                "battle": {
                    "party": { "table": "heroes", "starting": ["aria"] },
                    "enemies": { "table": "monsters" },
                    "skills": { "table": "spells" },
                    "levels": { "max": 20, "expPerLevel": 100 }
                }
            }))
            .unwrap(),
        );
        // Aria alone (5 HP, 1 ATK) always wipes against the Boss; overpowered Bryn
        // (999 HP, 999 ATK) sits in `data/heroes/` as a later recruit and must NOT
        // be included unless `party_override` explicitly requests him!
        files.insert(
            "data/heroes/aria.json".into(),
            br#"{"id":"aria","name":"Aria","hp":5,"attack":1,"defense":1,"speed":1,"skills":["poke"]}"#.to_vec(),
        );
        files.insert(
            "data/heroes/bryn.json".into(),
            br#"{"id":"bryn","name":"Bryn","hp":999,"attack":999,"defense":999,"speed":999,"skills":["nuke"]}"#.to_vec(),
        );
        files.insert(
            "data/monsters/boss.json".into(),
            br#"{"id":"boss","name":"Boss","hp":120,"attack":80,"defense":30,"speed":50,"skills":["nuke"]}"#.to_vec(),
        );
        files.insert(
            "data/spells/poke.json".into(),
            br#"{"id":"poke","name":"Poke","category":"attack","power":5}"#.to_vec(),
        );
        files.insert(
            "data/spells/nuke.json".into(),
            br#"{"id":"nuke","name":"Nuke","category":"attack","power":200}"#.to_vec(),
        );

        let proj = LoadedProject::load_with_files(std::sync::Arc::new(
            crate::vfs::MemoryFiles::new(files),
        ))
        .unwrap();
        let default_rep = simulate_battle(
            &proj,
            &BattleSimOptions {
                encounter_id: "boss".into(),
                runs: 5,
                party_level: Some(2),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            default_rep.win_rate, 0.0,
            "default simulation must use manifest battle.party.starting ([aria] only), got: {default_rep:?}"
        );
        assert!(!default_rep.skill_usage_counts.contains_key("nuke"));

        // Explicit `party_override` bringing Bryn wins 100%!
        let override_rep = simulate_battle(
            &proj,
            &BattleSimOptions {
                encounter_id: "boss".into(),
                runs: 5,
                party_override: Some(vec!["aria".into(), "bryn".into()]),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(override_rep.win_rate, 1.0);
    }

    #[test]
    fn playtest_move_steps_exact_tile_count_and_reports_suspended_scene_flags() {
        let mut files: HashMap<String, Vec<u8>> = HashMap::new();
        files.insert(
            ".dotzuki-editor.json".into(),
            serde_json::to_vec(&serde_json::json!({
                "name": "Exact Tile Move & Mid-Scene Flag",
                "dataRoot": "./data",
                "activities": [
                    { "id": "maps", "type": "map", "enabled": true, "config": { "mapsDir": "maps" } },
                    { "id": "scripts", "type": "script", "enabled": true, "config": { "scriptsDir": "maps" } }
                ],
                "game": { "entryMap": "Field" }
            }))
            .unwrap(),
        );
        files.insert(
            "data/maps/Field/map.tmx.json".into(),
            serde_json::to_vec(&serde_json::json!({
                "width": 10,
                "height": 10,
                "tilewidth": 16,
                "tileheight": 16,
                "layers": [
                    { "name": "ground", "width": 10, "height": 10, "data": vec![1u32; 100], "visible": true },
                    { "name": "collision", "width": 10, "height": 10, "data": vec![0u32; 100], "visible": false }
                ],
                "tilesets": [{ "firstgid": 1, "name": "ts", "tilewidth": 16, "tileheight": 16, "tilecount": 1 }]
            }))
            .unwrap(),
        );
        // 16x16 single-tile PNG
        let mut img = image::RgbaImage::new(16, 16);
        for px in img.pixels_mut() {
            *px = image::Rgba([0x40, 0xA0, 0x50, 0xFF]);
        }
        let mut png_cur = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut png_cur, image::ImageFormat::Png)
            .unwrap();
        files.insert("data/maps/Field/tileset.png".into(), png_cur.into_inner());
        files.insert(
            "data/maps/Field/script.scene".into(),
            br#"game_scene Field {
  @storyline("step_talk") {
    @trigger(map = "Field", coords = [5, 4])
    setFlag("SUSPENDED_FLAG_VISIBLE")
    @speaker("Guide") { "Stopped on exact tile (5, 4)!" }
  }
}
"#
            .to_vec(),
        );

        let proj = LoadedProject::load_with_files(std::sync::Arc::new(
            crate::vfs::MemoryFiles::new(files),
        ))
        .unwrap();
        // Start at (2, 4), move Right 2 tiles -> must land at (4, 4) (NOT overshoot to (6, 4)!),
        // then move Right 1 more tile onto (5, 4) -> triggers `step_talk`, suspending on dialogue
        // with `SUSPENDED_FLAG_VISIBLE` immediately reported in `save_snapshot.flags`!
        let (rep_two, _) = run_playtest_with_frame(
            LoadedProject::load_with_files(std::sync::Arc::clone(proj.files())).unwrap(),
            &PlaytestOptions {
                steps: parse_playtest_steps("move:Right:2").unwrap(),
                player_pos: Some((2, 4)),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            (
                rep_two.save_snapshot.player.x,
                rep_two.save_snapshot.player.y
            ),
            (4, 4),
            "move:Right:2 on 16px map must move exactly 2 tiles, not 4"
        );

        let (rep_three, _) = run_playtest_with_frame(
            proj,
            &PlaytestOptions {
                steps: parse_playtest_steps("move:Right:3").unwrap(),
                player_pos: Some((2, 4)),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            (
                rep_three.save_snapshot.player.x,
                rep_three.save_snapshot.player.y
            ),
            (5, 4)
        );
        assert!(rep_three.save_snapshot.active_dialogue.is_some());
        assert_eq!(
            rep_three.save_snapshot.flags.get("SUSPENDED_FLAG_VISIBLE"),
            Some(&true),
            "suspended scene VM setFlag must be visible in playtest snapshot"
        );

        // Consecutive `press:A:0, press:A:0` steps must emit two distinct
        // `just_pressed(A)` edges even with 0 settle frames!
        let mut two_line_files: HashMap<String, Vec<u8>> = HashMap::new();
        two_line_files.insert(
            ".dotzuki-editor.json".into(),
            serde_json::to_vec(&serde_json::json!({
                "name": "Zero Settle Tap Edge Test",
                "dataRoot": "./data",
                "activities": [
                    { "id": "scripts", "type": "script", "enabled": true, "config": { "scriptsDir": "scenes", "extension": ".scene" } }
                ]
            }))
            .unwrap(),
        );
        two_line_files.insert(
            "data/scenes/Main.scene".into(),
            br#"game_scene Main {
  @storyline("main") {
    @speaker("Guide") { "Line 1" }
    @speaker("Guide") { "Line 2" }
    setFlag("DISMISSED_BOTH_LINES")
  }
}
"#
            .to_vec(),
        );
        let tap_proj = LoadedProject::load_with_files(std::sync::Arc::new(
            crate::vfs::MemoryFiles::new(two_line_files),
        ))
        .unwrap();
        let tap_proj_cadence1 =
            LoadedProject::load_with_files(std::sync::Arc::clone(tap_proj.files())).unwrap();
        let (tap_rep, _) = run_playtest_with_frame(
            tap_proj,
            &PlaytestOptions {
                steps: parse_playtest_steps("press:A:0, press:A:0").unwrap(),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            tap_rep.save_snapshot.flags.get("DISMISSED_BOTH_LINES"),
            Some(&true),
            "press:A:0, press:A:0 must dismiss both dialogue lines via two distinct button edges"
        );
        assert!(tap_rep.save_snapshot.active_dialogue.is_none());

        // `auto_advance:2:1` (cadence == 1, tapping A on every frame) must also
        // register distinct `just_pressed(A)` edges on consecutive frames!
        let (cad1_rep, _) = run_playtest_with_frame(
            tap_proj_cadence1,
            &PlaytestOptions {
                steps: parse_playtest_steps("auto_advance:2:1").unwrap(),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            cad1_rep.save_snapshot.flags.get("DISMISSED_BOTH_LINES"),
            Some(&true),
            "auto_advance:2:1 must dismiss both dialogue lines on consecutive frames"
        );
        assert!(cad1_rep.save_snapshot.active_dialogue.is_none());
    }

    #[test]
    fn simulate_battle_honors_explicit_skill_rotation_over_defensive_heals_and_items() {
        let mut files: HashMap<String, Vec<u8>> = HashMap::new();
        files.insert(
            ".dotzuki-editor.json".into(),
            serde_json::to_vec(&serde_json::json!({
                "name": "Explicit Rotation Precedence",
                "dataRoot": "./data",
                "activities": [
                    {
                        "id": "data",
                        "type": "data",
                        "enabled": true,
                        "config": {
                            "tables": [
                                { "id": "heroes", "dir": "heroes", "fields": [] },
                                { "id": "monsters", "dir": "monsters", "fields": [] },
                                { "id": "spells", "dir": "spells", "fields": [] },
                                { "id": "items", "dir": "items", "fields": [] }
                            ]
                        }
                    }
                ],
                "battle": {
                    "party": { "table": "heroes" },
                    "enemies": { "table": "monsters" },
                    "skills": { "table": "spells" },
                    "resource": "mp",
                    "items": { "table": "items", "healField": "healHp", "starting": { "potion": 3 } }
                }
            }))
            .unwrap(),
        );
        // Aria has 100 HP / 50 MP, knows both `slash` (0 MP) and `mend` (heal 50 HP),
        // AND carries 3 Potions. The Boss brings Aria below 35% HP on turn 1 (75 dmg)
        // before Aria finishes it on turn 2/3. With `skill_rotation: ["slash"]`,
        // the simulator MUST stick strictly to `slash` rather than detouring into
        // `mend` or `item:Potion` below 35% HP!
        files.insert(
            "data/heroes/aria.json".into(),
            br#"{"id":"aria","name":"Aria","hp":100,"mp":50,"attack":25,"defense":10,"speed":20,"skills":["slash","mend"]}"#.to_vec(),
        );
        files.insert(
            "data/monsters/ogre.json".into(),
            br#"{"id":"ogre","name":"Ogre","hp":65,"mp":0,"attack":85,"defense":10,"speed":10,"skills":["club"]}"#.to_vec(),
        );
        files.insert(
            "data/spells/slash.json".into(),
            br#"{"id":"slash","name":"Slash","type":"attack","power":30,"mpCost":0,"accuracy":100}"#.to_vec(),
        );
        files.insert(
            "data/spells/mend.json".into(),
            br#"{"id":"mend","name":"Mend","type":"heal","heal":50,"mpCost":4,"accuracy":100}"#
                .to_vec(),
        );
        files.insert(
            "data/spells/club.json".into(),
            br#"{"id":"club","name":"Club","type":"attack","power":75,"mpCost":0,"accuracy":100}"#
                .to_vec(),
        );
        files.insert(
            "data/items/potion.json".into(),
            br#"{"id":"potion","name":"Potion","healHp":60}"#.to_vec(),
        );

        let proj = LoadedProject::load_with_files(std::sync::Arc::new(
            crate::vfs::MemoryFiles::new(files),
        ))
        .unwrap();
        let rep = simulate_battle(
            &proj,
            &BattleSimOptions {
                encounter_id: "ogre".into(),
                runs: 10,
                max_turns: 15,
                skill_rotation: vec!["slash".into()],
                ..Default::default()
            },
        )
        .unwrap();
        assert!(
            rep.skill_usage_counts.get("slash").copied().unwrap_or(0) > 0,
            "expected `slash` usage: {:?}",
            rep.skill_usage_counts
        );
        assert_eq!(
            rep.skill_usage_counts.get("mend").copied().unwrap_or(0),
            0,
            "explicit skill_rotation must not be preempted by <35% HP heal skills: {:?}",
            rep.skill_usage_counts
        );
        assert_eq!(
            rep.skill_usage_counts
                .get("item:Potion")
                .copied()
                .unwrap_or(0),
            0,
            "explicit skill_rotation must not be preempted by <35% HP healing items: {:?}",
            rep.skill_usage_counts
        );
    }

    #[test]
    fn simulate_battle_applies_lower_level_override_before_learnset_unlock() {
        let mut files: HashMap<String, Vec<u8>> = HashMap::new();
        files.insert(
            ".dotzuki-editor.json".into(),
            serde_json::to_vec(&serde_json::json!({
                "name": "Learnset Level Override",
                "dataRoot": "./data",
                "activities": [
                    {
                        "id": "data",
                        "type": "data",
                        "enabled": true,
                        "config": {
                            "tables": [
                                { "id": "heroes", "dir": "heroes", "fields": [] },
                                { "id": "monsters", "dir": "monsters", "fields": [] },
                                { "id": "spells", "dir": "spells", "fields": [] }
                            ]
                        }
                    }
                ],
                "battle": {
                    "party": { "table": "heroes" },
                    "enemies": { "table": "monsters" },
                    "skills": { "table": "spells" },
                    "resource": "mp",
                    "levels": { "growth": 0.10 }
                }
            }))
            .unwrap(),
        );
        // Aria is authored at record level 3 with a level-3 learnset skill `fire-bolt`.
        // Simulating at `--level 1` MUST resolve effective level 1 BEFORE unlocking
        // `learnset`, so `fire-bolt` is NOT available at level 1!
        files.insert(
            "data/heroes/aria.json".into(),
            serde_json::to_vec(&serde_json::json!({
                "id": "aria",
                "name": "Aria",
                "level": 3,
                "hp": 100,
                "mp": 40,
                "attack": 20,
                "defense": 10,
                "speed": 15,
                "skills": ["poke"],
                "learnset": [
                    { "level": 3, "skill": "fire-bolt" }
                ]
            }))
            .unwrap(),
        );
        files.insert(
            "data/monsters/dummy.json".into(),
            br#"{"id":"dummy","name":"Dummy","hp":50,"mp":0,"attack":5,"defense":10,"speed":5,"skills":["poke"]}"#.to_vec(),
        );
        files.insert(
            "data/spells/poke.json".into(),
            br#"{"id":"poke","name":"Poke","type":"attack","power":20,"mpCost":0,"accuracy":100}"#
                .to_vec(),
        );
        files.insert(
            "data/spells/fire-bolt.json".into(),
            br#"{"id":"fire-bolt","name":"Fire Bolt","type":"attack","power":80,"mpCost":5,"accuracy":100}"#.to_vec(),
        );

        let proj = LoadedProject::load_with_files(std::sync::Arc::new(
            crate::vfs::MemoryFiles::new(files),
        ))
        .unwrap();

        let lv1_rep = simulate_battle(
            &proj,
            &BattleSimOptions {
                encounter_id: "dummy".into(),
                runs: 5,
                party_level: Some(1),
                skill_rotation: vec!["fire-bolt".into()],
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            lv1_rep
                .skill_usage_counts
                .get("fire-bolt")
                .copied()
                .unwrap_or(0),
            0,
            "level-3 learnset skill must not be unlocked when simulating at --level 1: {:?}",
            lv1_rep.skill_usage_counts
        );
        assert!(lv1_rep.skill_usage_counts.get("poke").copied().unwrap_or(0) > 0);

        let lv3_rep = simulate_battle(
            &proj,
            &BattleSimOptions {
                encounter_id: "dummy".into(),
                runs: 5,
                party_level: Some(3),
                skill_rotation: vec!["fire-bolt".into()],
                ..Default::default()
            },
        )
        .unwrap();
        assert!(
            lv3_rep
                .skill_usage_counts
                .get("fire-bolt")
                .copied()
                .unwrap_or(0)
                > 0,
            "level-3 learnset skill must unlock at --level 3: {:?}",
            lv3_rep.skill_usage_counts
        );
    }

    #[test]
    fn simulate_battle_cleans_up_trace_on_init_error_and_handles_large_u32_hp() {
        let mut files: HashMap<String, Vec<u8>> = HashMap::new();
        files.insert(
            ".dotzuki-editor.json".into(),
            serde_json::to_vec(&serde_json::json!({
                "name": "Trace Guard & Big HP",
                "dataRoot": "./data",
                "activities": [
                    {
                        "id": "data",
                        "type": "data",
                        "enabled": true,
                        "config": {
                            "tables": [
                                { "id": "heroes", "dir": "heroes", "fields": [] },
                                { "id": "monsters", "dir": "monsters", "fields": [] },
                                { "id": "spells", "dir": "spells", "fields": [] }
                            ]
                        }
                    }
                ],
                "battle": {
                    "party": { "table": "heroes" },
                    "enemies": { "table": "monsters" },
                    "skills": { "table": "spells" }
                }
            }))
            .unwrap(),
        );
        // 100,000,000 HP (> u32::MAX / 100 = 42,949,672) exercises u64 HP% widening
        files.insert(
            "data/heroes/titan.json".into(),
            br#"{"id":"titan","name":"Titan","hp":100000000,"attack":60000000,"defense":10,"speed":20,"skills":["smash","mend"]}"#.to_vec(),
        );
        files.insert(
            "data/monsters/colossus.json".into(),
            br#"{"id":"colossus","name":"Colossus","hp":80000000,"attack":70000000,"defense":10,"speed":10,"skills":["smash"]}"#.to_vec(),
        );
        files.insert(
            "data/spells/smash.json".into(),
            br#"{"id":"smash","name":"Smash","type":"attack","power":10,"accuracy":100}"#.to_vec(),
        );
        files.insert(
            "data/spells/mend.json".into(),
            br#"{"id":"mend","name":"Mend","type":"heal","heal":50000000,"accuracy":100}"#.to_vec(),
        );

        let proj = LoadedProject::load_with_files(std::sync::Arc::new(
            crate::vfs::MemoryFiles::new(files),
        ))
        .unwrap();

        // 1. Failing battle init (`party_override` naming nonexistent member) returns cleanly.
        let err = simulate_battle(
            &proj,
            &BattleSimOptions {
                encounter_id: "colossus".into(),
                runs: 3,
                party_override: Some(vec!["no_such_hero".into()]),
                ..Default::default()
            },
        );
        assert!(err.is_err());

        // 2. Large u32 HP (> 42,949,672) must simulate without multiplication overflow!
        let big_rep = simulate_battle(
            &proj,
            &BattleSimOptions {
                encounter_id: "colossus".into(),
                runs: 5,
                max_turns: 10,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(big_rep.runs, 5);

        // 3. Headless Monte Carlo `simulate_battle` must perform ZERO `.png`
        //    sprite reads across all runs!
        struct CountingPngFiles {
            inner: crate::vfs::MemoryFiles,
            png_reads: std::sync::atomic::AtomicUsize,
        }
        impl crate::vfs::ProjectFiles for CountingPngFiles {
            fn read(&self, path: &str) -> anyhow::Result<Vec<u8>> {
                if path.to_ascii_lowercase().ends_with(".png") {
                    self.png_reads
                        .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                }
                self.inner.read(path)
            }
            fn read_bytes(&self, path: &str) -> anyhow::Result<std::borrow::Cow<'_, [u8]>> {
                if path.to_ascii_lowercase().ends_with(".png") {
                    self.png_reads
                        .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                }
                self.inner.read_bytes(path)
            }
            fn list(&self, prefix: &str) -> Vec<String> {
                self.inner.list(prefix)
            }
            fn exists(&self, path: &str) -> bool {
                self.inner.exists(path)
            }
        }

        let mut sprite_files = HashMap::new();
        sprite_files.insert(
            ".dotzuki-editor.json".into(),
            serde_json::to_vec(&serde_json::json!({
                "name": "HeadlessNoSpriteReads",
                "dataRoot": "./data",
                "gfxRoot": "./gfx",
                "activities": [{
                    "id": "data",
                    "type": "data",
                    "enabled": true,
                    "config": {
                        "tables": [
                            { "id": "heroes", "dir": "heroes", "fields": [] },
                            { "id": "monsters", "dir": "monsters", "fields": [] },
                            { "id": "spells", "dir": "spells", "fields": [] }
                        ]
                    }
                }],
                "battle": {
                    "party": { "table": "heroes" },
                    "enemies": { "table": "monsters" },
                    "skills": { "table": "spells" }
                }
            }))
            .unwrap(),
        );
        sprite_files.insert(
            "data/heroes/titan.json".into(),
            br#"{"id":"titan","name":"Titan","hp":80,"attack":25,"defense":10,"speed":20,"battleSprite":"battle/titan.png","skills":["smash"]}"#.to_vec(),
        );
        sprite_files.insert(
            "data/monsters/colossus.json".into(),
            br#"{"id":"colossus","name":"Colossus","hp":40,"attack":12,"defense":8,"speed":10,"battleSprite":"battle/colossus.png","skills":["smash"]}"#.to_vec(),
        );
        sprite_files.insert(
            "data/spells/smash.json".into(),
            br#"{"id":"smash","name":"Smash","type":"attack","power":20,"accuracy":100}"#.to_vec(),
        );
        // Deliberately store non-PNG sentinel bytes at the sprite paths so any
        // read attempt would both increment `png_reads` and log/fail decoding.
        sprite_files.insert("gfx/battle/titan.png".into(), b"NOT_A_PNG".to_vec());
        sprite_files.insert("gfx/battle/colossus.png".into(), b"NOT_A_PNG".to_vec());

        let counter = std::sync::Arc::new(CountingPngFiles {
            inner: crate::vfs::MemoryFiles::new(sprite_files),
            png_reads: std::sync::atomic::AtomicUsize::new(0),
        });
        let counted_proj = LoadedProject::load_with_files(
            std::sync::Arc::clone(&counter) as std::sync::Arc<dyn crate::vfs::ProjectFiles>
        )
        .unwrap();
        counter
            .png_reads
            .store(0, std::sync::atomic::Ordering::SeqCst);

        let sim_rep = simulate_battle(
            &counted_proj,
            &BattleSimOptions {
                encounter_id: "colossus".into(),
                runs: 25,
                max_turns: 20,
                party_level: Some(3),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(sim_rep.runs, 25);
        assert_eq!(
            counter.png_reads.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "simulate_battle must skip all combatant sprite PNG reads across Monte Carlo runs"
        );
    }

    #[test]
    fn playtest_move_settles_in_progress_interpolation_before_initiating_new_tile() {
        let mut files = std::collections::HashMap::new();
        files.insert(
            ".dotzuki-editor.json".into(),
            br#"{"name":"MoveSettle","dataRoot":"./data","activities":[{"id":"maps","type":"map","enabled":true,"config":{"mapsDir":"maps"}}],"game":{"entryMap":"Field"}}"#
                .to_vec(),
        );
        files.insert(
            "data/maps/Field/map.tmx.json".into(),
            br#"{"width":8,"height":8,"tilewidth":16,"tileheight":16,"layers":[{"name":"Ground","type":"tilelayer","width":8,"height":8,"data":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1]}],"tilesets":[{"firstgid":1,"name":"tileset","tilewidth":16,"tileheight":16,"tilecount":1}]}"#
                .to_vec(),
        );
        let png_bytes =
            include_bytes!("../../../../examples/vertical-slice/data/maps/Clearing/tileset.png")
                .to_vec();
        files.insert("data/maps/Field/tileset.png".into(), png_bytes);
        let mem: std::sync::Arc<dyn crate::vfs::ProjectFiles> =
            std::sync::Arc::new(crate::vfs::MemoryFiles::new(files));

        let baseline = run_playtest(
            LoadedProject::load_with_files(std::sync::Arc::clone(&mem)).unwrap(),
            &PlaytestOptions {
                steps: parse_playtest_steps("wait:1").unwrap(),
                ..Default::default()
            },
        )
        .unwrap();
        let (sx, sy) = (
            baseline.save_snapshot.player.x,
            baseline.save_snapshot.player.y,
        );

        // `hold:Right:1` begins moving right (1/8 of a 16px tile); `move:Down:1`
        // must let that rightward step finish on `(sx + 1, sy)` and then complete
        // a full downward step onto `(sx + 1, sy + 1)`.
        let moved = run_playtest(
            LoadedProject::load_with_files(mem).unwrap(),
            &PlaytestOptions {
                steps: parse_playtest_steps("hold:Right:1,move:Down:1").unwrap(),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            (moved.save_snapshot.player.x, moved.save_snapshot.player.y),
            (sx + 1, sy + 1),
            "expected player to settle rightward step then move 1 tile down, got {:?}",
            moved.save_snapshot.player
        );

        // Large 128×128-pixel tiles require 64 walk frames PLUS 20 warp fade
        // frames (84+ frames total > old 64-frame cap): `move:Right:1` onto a
        // warp must finish the entire walk + warp transition and report the
        // destination map!
        let mut big_tile_png = Vec::new();
        {
            let mut img = image::RgbaImage::new(128, 128);
            for px in img.pixels_mut() {
                *px = image::Rgba([0x30, 0x70, 0x90, 0xFF]);
            }
            let mut cur = std::io::Cursor::new(&mut big_tile_png);
            image::DynamicImage::ImageRgba8(img)
                .write_to(&mut cur, image::ImageFormat::Png)
                .unwrap();
        }
        let mut big_files = std::collections::HashMap::new();
        big_files.insert(
            ".dotzuki-editor.json".into(),
            br#"{"name":"BigTileWarp","dataRoot":"./data","activities":[{"id":"maps","type":"map","enabled":true,"config":{"mapsDir":"maps"}}],"game":{"entryMap":"Hall"}}"#
                .to_vec(),
        );
        for m in ["Hall", "Annex"] {
            big_files.insert(
                format!("data/maps/{m}/map.tmx.json"),
                br#"{"width":4,"height":4,"tilewidth":128,"tileheight":128,"layers":[{"name":"Ground","type":"tilelayer","width":4,"height":4,"data":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1]}],"tilesets":[{"firstgid":1,"name":"ts","tilewidth":128,"tileheight":128,"tilecount":1}]}"#
                    .to_vec(),
            );
            big_files.insert(format!("data/maps/{m}/tileset.png"), big_tile_png.clone());
        }
        big_files.insert(
            "data/maps/Hall/objects.json".into(),
            br#"{"warps":[{"x":3,"y":2,"dest_map":"Annex","dest_x":1,"dest_y":1}]}"#.to_vec(),
        );
        let big_proj = LoadedProject::load_with_files(std::sync::Arc::new(
            crate::vfs::MemoryFiles::new(big_files),
        ))
        .unwrap();
        let warped = run_playtest(
            big_proj,
            &PlaytestOptions {
                player_pos: Some((2, 2)),
                steps: parse_playtest_steps("move:Right:1").unwrap(),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(warped.save_snapshot.map.as_deref(), Some("Annex"));
        assert_eq!(
            (warped.save_snapshot.player.x, warped.save_snapshot.player.y),
            (1, 1)
        );
    }

    #[test]
    fn seeded_playtests_are_reproducible_and_derive_distinct_per_battle_prng_streams() {
        // Two identical consecutive battles in one seeded playtest (`startBattle("goblin")`
        // twice, healing to full between them so starting stats/HP are 100% identical):
        // with `rng_seed`, repeated battles MUST NOT replay identical byte-0 damage/hit rolls,
        // while re-running the playtest with the same `seed` MUST reproduce the exact outcome!
        let mut files = std::collections::HashMap::new();
        files.insert(
            ".dotzuki-editor.json".into(),
            serde_json::to_vec(&serde_json::json!({
                "name": "SeededBattles",
                "dataRoot": "./data",
                "activities": [
                    { "id": "scripts", "type": "script", "enabled": true, "config": { "scriptsDir": "scenes", "extension": ".scene" } },
                    {
                        "id": "data",
                        "type": "data",
                        "enabled": true,
                        "config": {
                            "tables": [
                                { "id": "party", "dir": "party" },
                                { "id": "enemies", "dir": "enemies" },
                                { "id": "skills", "dir": "skills" }
                            ]
                        }
                    }
                ],
                "battle": {
                    "party": { "table": "party", "starting": ["hero"] },
                    "enemies": { "table": "enemies" },
                    "skills": { "table": "skills", "field": "skills" },
                    "stats": { "hp": "hp", "attack": "atk", "defense": "def", "speed": "spd" }
                }
            }))
            .unwrap(),
        );
        files.insert(
            "data/party/hero.json".into(),
            br#"{"id":"hero","name":"Hero","hp":500,"atk":45,"def":10,"spd":30,"skills":["strike"]}"#.to_vec(),
        );
        files.insert(
            "data/skills/strike.json".into(),
            br#"{"id":"strike","name":"Strike","power":40,"accuracy":70}"#.to_vec(),
        );
        files.insert(
            "data/enemies/goblin.json".into(),
            br#"{"id":"goblin","name":"Goblin","hp":120,"atk":35,"def":5,"spd":10,"skills":["strike"]}"#.to_vec(),
        );
        files.insert(
            "data/scenes/Main.scene".into(),
            br#"game_scene Main {
  @storyline("main") {
    startBattle("goblin")
    setFlag("B1_DONE")
    @if (getFlag("RUN_SECOND")) {
      startBattle("goblin")
      setFlag("B2_DONE")
    }
  }
}
"#
            .to_vec(),
        );

        let mem: std::sync::Arc<dyn crate::vfs::ProjectFiles> =
            std::sync::Arc::new(crate::vfs::MemoryFiles::new(files));

        // 1. Two runs with the same `seed: Some(77)` must produce byte-identical reports
        let opts_b1 = PlaytestOptions {
            seed: Some(77),
            steps: vec![PlaytestStep::AutoAdvance {
                frames: 600,
                cadence: 2,
            }],
            ..Default::default()
        };
        let opts_b2 = PlaytestOptions {
            seed: Some(77),
            initial_flags: HashMap::from([("RUN_SECOND".into(), true)]),
            steps: vec![PlaytestStep::AutoAdvance {
                frames: 1200,
                cadence: 2,
            }],
            ..Default::default()
        };
        let r2_first = run_playtest(
            LoadedProject::load_with_files(std::sync::Arc::clone(&mem)).unwrap(),
            &opts_b2,
        )
        .unwrap();
        let r2_second = run_playtest(
            LoadedProject::load_with_files(std::sync::Arc::clone(&mem)).unwrap(),
            &opts_b2,
        )
        .unwrap();
        assert_eq!(r2_first.save_snapshot.flags.get("B2_DONE"), Some(&true));
        assert_eq!(r2_first.save_snapshot.party, r2_second.save_snapshot.party);
        assert_eq!(r2_first.frames_executed, r2_second.frames_executed);

        // 2. Compare damage dealt in Battle #1 (`500 - hp1`) vs Battle #2 (`hp1 - hp2`):
        //    identical actions against identical Goblins must NOT replay identical byte-0 rolls!
        let r1_only = run_playtest(LoadedProject::load_with_files(mem).unwrap(), &opts_b1).unwrap();
        assert_eq!(r1_only.save_snapshot.flags.get("B1_DONE"), Some(&true));
        let hp_after_battle1 = r1_only.save_snapshot.party[0].hp;
        let hp_after_battle2 = r2_first.save_snapshot.party[0].hp;
        let dmg_battle1 = 500u32.saturating_sub(hp_after_battle1);
        let dmg_battle2 = hp_after_battle1.saturating_sub(hp_after_battle2);
        assert_ne!(
            dmg_battle1, dmg_battle2,
            "consecutive identical battles must draw distinct PRNG streams instead of replaying byte 0"
        );
    }

    #[test]
    fn playtest_max_frames_bounds_actual_movement_and_settling_on_large_tiles() {
        // 128×128px tile map where even a blocked `Move` tile executes 64 updates:
        // `move:Right:600` attempts 38,400 frames and MUST stop at `max_frames: Some(36_000)`.
        let mut big_files: HashMap<String, Vec<u8>> = HashMap::new();
        big_files.insert(
            ".dotzuki-editor.json".into(),
            br#"{"name":"BigTileCap","dataRoot":"./data","activities":[{"id":"maps","type":"map","enabled":true,"config":{"mapsDir":"maps"}}],"game":{"entryMap":"Big","titleScreen":false}}"#
                .to_vec(),
        );
        big_files.insert(
            "data/maps/Big/map.tmx.json".into(),
            br#"{"width":2,"height":2,"tilewidth":128,"tileheight":128,"layers":[{"name":"ground","type":"tilelayer","width":2,"height":2,"data":[1,1,1,1]},{"name":"collision","type":"tilelayer","width":2,"height":2,"data":[0,1,0,1]}],"tilesets":[{"firstgid":1,"name":"ts","tilewidth":128,"tileheight":128,"tilecount":1}]}"#
                .to_vec(),
        );
        let mut tile128 = Vec::new();
        image::write_buffer_with_format(
            &mut std::io::Cursor::new(&mut tile128),
            &vec![100u8; 128 * 128 * 4],
            128,
            128,
            image::ColorType::Rgba8,
            image::ImageFormat::Png,
        )
        .unwrap();
        big_files.insert("data/maps/Big/tileset.png".into(), tile128);
        let mem: std::sync::Arc<dyn crate::vfs::ProjectFiles> =
            std::sync::Arc::new(MemoryFiles::new(big_files));

        let err = run_playtest(
            LoadedProject::load_with_files(std::sync::Arc::clone(&mem)).unwrap(),
            &PlaytestOptions {
                player_pos: Some((0, 0)),
                steps: parse_playtest_steps("move:Right:600").unwrap(),
                max_frames: Some(36_000),
                ..Default::default()
            },
        )
        .expect_err("600 blocked 128px-tile moves (38,400 frames) must exceed 36,000 max_frames");
        assert!(
            err.to_string().contains("exceeded maximum frame budget"),
            "unexpected error: {err:#}"
        );

        // An in-budget 128px-tile run (`move:Right:10` = 640 frames <= 36,000) succeeds!
        let ok = run_playtest(
            LoadedProject::load_with_files(std::sync::Arc::clone(&mem)).unwrap(),
            &PlaytestOptions {
                player_pos: Some((0, 0)),
                steps: parse_playtest_steps("move:Right:10").unwrap(),
                max_frames: Some(36_000),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(ok.frames_executed, 640);

        // Out-of-bounds seeded `player_pos` (including negative and `i32::MAX` overflow coords)
        // must fail cleanly before placing the actor!
        for bad_pos in [(2, 0), (100, 100), (-1, 0), (i32::MAX, i32::MIN)] {
            let pos_err = run_playtest(
                LoadedProject::load_with_files(std::sync::Arc::clone(&mem)).unwrap(),
                &PlaytestOptions {
                    player_pos: Some(bad_pos),
                    steps: parse_playtest_steps("frames:1").unwrap(),
                    ..Default::default()
                },
            )
            .expect_err("out-of-bounds seeded player_pos must fail");
            assert!(
                pos_err.to_string().contains("outside map 'Big' bounds"),
                "expected bounds diagnostic for {bad_pos:?}, got: {pos_err:#}"
            );
        }
    }
}
