//! `dotzuki check` — CLI front-end over [`dotzuki_runner::check`].
//!
//! All VFS-backed project integrity checks live in `dotzuki_runner::check` so
//! the CLI, MCP server, and WASM editor bridge share one implementation.

use std::fs;
use std::path::Path;

use anyhow::{Context, Result};
pub use dotzuki_runner::check::*;
#[cfg(test)]
use dotzuki_runner::manifest::Manifest;

/// CLI options controlling `dotzuki check` output format and strictness.
#[derive(Debug, Clone, Copy, Default)]
pub struct CheckOptions {
    /// Promote cross-reference warnings to blocking errors.
    pub strict: bool,
    /// Emit structured JSON diagnostics on stdout instead of human prose.
    pub json: bool,
}

#[allow(dead_code)]
pub fn run(dir: &Path) -> Result<()> {
    run_with_options(dir, &CheckOptions::default())
}

/// Validate a standalone `rules.ron` file using the runtime `dotzuki-rules`
/// deserializer and closed-vocabulary semantic validator (`dotzuki_runner::validate_ruleset`).
pub fn run_rules_only(rules_path: &Path, json_out: bool) -> Result<()> {
    let text = fs::read_to_string(rules_path)
        .with_context(|| format!("failed to read {}", rules_path.display()))?;
    let diags = dotzuki_runner::validate_ruleset(&text);
    if diags.is_empty() {
        if json_out {
            println!(r#"{{"ok":true,"diagnostics":[]}}"#);
        } else {
            println!("OK — valid ruleset ({})", rules_path.display());
        }
        Ok(())
    } else {
        if json_out {
            println!(
                "{}",
                serde_json::json!({
                    "ok": false,
                    "diagnostics": diags,
                })
            );
        } else {
            for d in &diags {
                eprintln!("error: {d}");
            }
        }
        std::process::exit(1);
    }
}

pub fn run_with_options(dir: &Path, opts: &CheckOptions) -> Result<()> {
    let diags = diagnose_with_options(dir, opts.strict)?;

    if opts.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&diags.to_json_summary())?
        );
        if diags.total() > 0 {
            std::process::exit(1);
        }
        return Ok(());
    }

    println!("Project: {} ({})", diags.manifest.name, dir.display());
    println!("DSL dirs:");
    for d in &diags.dsl_dirs {
        if d.is_dir() {
            println!("  {}", d.display());
        } else {
            println!("  {} (missing, skipped)", d.display());
        }
    }
    println!(
        "Compiled: {} scene(s), {} layout(s), {} theme(s), {} style(s) from {} file(s)",
        diags.report.scenes.len(),
        diags.report.ui_layouts.len(),
        diags.report.themes.len(),
        diags.report.styles.len(),
        diags.report.files.len()
    );

    for warn in &diags.warnings {
        eprintln!("warning: {warn}");
    }

    let total = diags.total();
    if total == 0 {
        if diags.warnings.is_empty() {
            println!("OK — no diagnostics");
        } else {
            println!("OK — 0 error(s), {} warning(s)", diags.warnings.len());
        }
        return Ok(());
    }
    for diag in diags.all() {
        eprintln!("error: {}", diag);
    }
    eprintln!("check failed: {} diagnostic(s)", total);
    std::process::exit(1);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    static NEXT_ID: AtomicU32 = AtomicU32::new(0);

    /// Unique temp directory, removed on drop.
    struct TestDir(std::path::PathBuf);

    impl TestDir {
        fn new(test: &str) -> Self {
            let id = NEXT_ID.fetch_add(1, Ordering::SeqCst);
            let dir = std::env::temp_dir().join(format!(
                "dotzuki-cli-check-{test}-{}-{id}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            TestDir(dir)
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    // Mirrors the editor's real manifest shape: field entries are objects
    // with `key`/`type` (string fields are also accepted for hand-grown
    // projects — covered by the runner's manifest unit tests).
    const TABLES: &str = r#"[
        { "id": "heroes", "dir": "heroes",
          "fields": [ {"key": "name", "type": "string", "required": true}, {"key": "hp", "type": "number"},
                      {"key": "atk", "type": "number"}, {"key": "def", "type": "number"},
                      {"key": "spd", "type": "number"}, {"key": "mp", "type": "number"},
                      {"key": "skills", "type": "array"} ] },
        { "id": "monsters", "dir": "monsters",
          "fields": [ {"key": "name"}, {"key": "hp"}, {"key": "atk"}, {"key": "def"},
                      {"key": "spd"}, {"key": "mp"}, {"key": "skills"} ] },
        { "id": "spells", "dir": "spells",
          "fields": ["name", "type", "power", "mpCost"] },
        { "id": "items", "dir": "items",
          "fields": ["name", "healHp", "effect"] },
        { "id": "encounters", "dir": "encounters",
          "fields": ["name", "enemies", "trainer", "money"] }
    ]"#;

    /// Write a project with a data activity (`TABLES`) and a battle section
    /// assembled from the given JSON fragments.
    fn write_project(
        test: &str,
        battle: serde_json::Value,
        rules_ron: Option<&str>,
    ) -> (TestDir, Manifest) {
        let tmp = TestDir::new(test);
        let root = tmp.0.join("proj");
        fs::create_dir_all(&root).unwrap();
        let manifest = serde_json::json!({
            "name": "proj",
            "dataRoot": "./data",
            "gfxRoot": "./gfx",
            "activities": [
                { "id": "maps", "type": "map", "config": { "mapsDir": "maps" } },
                { "id": "story", "type": "story", "config": { "scenesDir": "maps" } },
                { "id": "data", "type": "data", "config": { "tables": serde_json::from_str::<serde_json::Value>(TABLES).unwrap() } }
            ],
            "battle": battle,
        });
        fs::write(
            root.join(".dotzuki-editor.json"),
            serde_json::to_string_pretty(&manifest).unwrap(),
        )
        .unwrap();
        if let Some(ron) = rules_ron {
            fs::create_dir_all(root.join("data")).unwrap();
            fs::write(root.join("data/rules.ron"), ron).unwrap();
        }
        let parsed: Manifest = serde_json::from_value(manifest).unwrap();
        (tmp, parsed)
    }

    fn valid_battle() -> serde_json::Value {
        serde_json::json!({
            "party": { "table": "heroes" },
            "enemies": { "table": "monsters" },
            "encounters": { "table": "encounters" },
            "skills": { "table": "spells" },
            "items": { "table": "items", "healField": "healHp" },
            "stats": { "hp": "hp", "attack": "atk", "defense": "def", "speed": "spd" },
            "resource": "mp",
        })
    }

    #[test]
    fn valid_battle_section_passes() {
        let (tmp, manifest) = write_project(
            "valid",
            valid_battle(),
            Some("Ruleset(types: [\"fire\"], type_chart: [])"),
        );
        let diags = battle_diagnostics(&manifest, &tmp.0.join("proj"));
        assert!(diags.is_empty(), "{diags:?}");
    }

    #[test]
    fn no_battle_section_is_not_checked() {
        let tmp = TestDir::new("none");
        let manifest: Manifest = serde_json::from_value(serde_json::json!({
            "name": "proj",
            "dataRoot": "./data",
        }))
        .unwrap();
        assert!(battle_diagnostics(&manifest, tmp.0.as_path()).is_empty());
    }

    #[test]
    fn unknown_table_id_is_a_diagnostic() {
        let mut battle = valid_battle();
        battle["enemies"] = serde_json::json!({ "table": "beasts" });
        let (tmp, manifest) = write_project("badtable", battle, None);
        let diags = battle_diagnostics(&manifest, &tmp.0.join("proj"));
        assert!(
            diags
                .iter()
                .any(|d| d.contains("beasts") && d.contains("battle.enemies.table")),
            "{diags:?}"
        );
    }

    #[test]
    fn unknown_stat_field_is_a_diagnostic() {
        let mut battle = valid_battle();
        battle["stats"] = serde_json::json!({ "attack": "attack" }); // tables declare "atk"
        let (tmp, manifest) = write_project("badstat", battle, None);
        let diags = battle_diagnostics(&manifest, &tmp.0.join("proj"));
        assert!(
            diags
                .iter()
                .any(|d| d.contains("battle.stats.attack") && d.contains("attack")),
            "{diags:?}"
        );
    }

    #[test]
    fn unknown_skill_cost_field_is_a_diagnostic() {
        let mut battle = valid_battle();
        battle["skills"] = serde_json::json!({ "table": "spells", "costField": "cost" });
        let (tmp, manifest) = write_project("badcost", battle, None);
        let diags = battle_diagnostics(&manifest, &tmp.0.join("proj"));
        assert!(
            diags
                .iter()
                .any(|d| d.contains("battle.skills.costField") && d.contains("cost")),
            "{diags:?}"
        );
    }

    #[test]
    fn valid_items_block_passes() {
        let mut battle = valid_battle();
        battle["items"] = serde_json::json!({ "table": "items", "healField": "healHp", "starting": { "potion": 3 } });
        let (tmp, manifest) = write_project("gooditems", battle, None);
        let diags = battle_diagnostics(&manifest, &tmp.0.join("proj"));
        assert!(diags.is_empty(), "{diags:?}");
    }

    #[test]
    fn unknown_items_table_is_a_diagnostic() {
        let mut battle = valid_battle();
        battle["items"] = serde_json::json!({ "table": "goods" });
        let (tmp, manifest) = write_project("baditemtable", battle, None);
        let diags = battle_diagnostics(&manifest, &tmp.0.join("proj"));
        assert!(
            diags
                .iter()
                .any(|d| d.contains("goods") && d.contains("battle.items.table")),
            "{diags:?}"
        );
    }

    #[test]
    fn unknown_items_heal_field_is_a_diagnostic() {
        let mut battle = valid_battle();
        battle["items"] = serde_json::json!({ "table": "items", "healField": "healAmount" });
        let (tmp, manifest) = write_project("badhealfield", battle, None);
        let diags = battle_diagnostics(&manifest, &tmp.0.join("proj"));
        assert!(
            diags
                .iter()
                .any(|d| d.contains("battle.items.healField") && d.contains("healAmount")),
            "{diags:?}"
        );
    }

    #[test]
    fn valid_encounters_block_passes() {
        let mut battle = valid_battle();
        battle["encounters"] = serde_json::json!({ "table": "encounters" });
        let (tmp, manifest) = write_project("goodencounters", battle, None);
        let diags = battle_diagnostics(&manifest, &tmp.0.join("proj"));
        assert!(diags.is_empty(), "{diags:?}");
    }

    #[test]
    fn unknown_encounters_table_is_a_diagnostic() {
        let mut battle = valid_battle();
        battle["encounters"] = serde_json::json!({ "table": "trainers" });
        let (tmp, manifest) = write_project("badenctable", battle, None);
        let diags = battle_diagnostics(&manifest, &tmp.0.join("proj"));
        assert!(
            diags
                .iter()
                .any(|d| d.contains("trainers") && d.contains("battle.encounters.table")),
            "{diags:?}"
        );
    }

    #[test]
    fn encounters_table_without_enemies_field_is_a_diagnostic() {
        // "monsters" exists but declares no `enemies` list field.
        let mut battle = valid_battle();
        battle["encounters"] = serde_json::json!({ "table": "monsters" });
        let (tmp, manifest) = write_project("badencfield", battle, None);
        let diags = battle_diagnostics(&manifest, &tmp.0.join("proj"));
        assert!(
            diags.iter().any(|d| d.contains("battle.encounters")
                && d.contains("enemies")
                && d.contains("monsters")),
            "{diags:?}"
        );
    }

    #[test]
    fn malformed_rules_ron_is_a_diagnostic() {
        let (tmp, manifest) = write_project("badron", valid_battle(), Some("Ruleset(types: ["));
        let diags = battle_diagnostics(&manifest, &tmp.0.join("proj"));
        assert!(
            diags
                .iter()
                .any(|d| d.contains("battle.rules") && d.contains("rules.ron")),
            "{diags:?}"
        );
    }

    #[test]
    fn declared_missing_rules_path_is_a_diagnostic() {
        let mut battle = valid_battle();
        battle["rules"] = serde_json::json!("data/typo.ron");
        let (tmp, manifest) = write_project("missingrules", battle, None);
        let diags = battle_diagnostics(&manifest, &tmp.0.join("proj"));
        assert!(
            diags
                .iter()
                .any(|d| d.contains("battle.rules") && d.contains("typo.ron")),
            "{diags:?}"
        );
    }

    #[test]
    fn undeclared_rules_with_missing_default_file_passes() {
        let (tmp, manifest) = write_project("nodefault", valid_battle(), None);
        let diags = battle_diagnostics(&manifest, &tmp.0.join("proj"));
        assert!(diags.is_empty(), "{diags:?}");
    }

    #[test]
    fn declared_existing_rules_path_validates_content() {
        let mut battle = valid_battle();
        battle["rules"] = serde_json::json!("data/rules.ron");
        let (tmp, manifest) = write_project("declaredbad", battle, Some("Ruleset(types: ["));
        let diags = battle_diagnostics(&manifest, &tmp.0.join("proj"));
        assert!(
            diags
                .iter()
                .any(|d| d.contains("battle.rules") && d.contains("rules.ron")),
            "{diags:?}"
        );
    }

    #[test]
    fn valid_hooks_pass() {
        let ron = r#"Ruleset(
            stats: ["hp", "attack", "defense", "speed"],
            resources: ["mp"],
            effects: [
                Effect(id: "venom-sting", kind: Move, power: 15, hooks: [
                    Hook(on: "DamagingHit", chance: [30, 100], do: [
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
        let (tmp, manifest) = write_project("goodhooks", valid_battle(), Some(ron));
        let diags = battle_diagnostics(&manifest, &tmp.0.join("proj"));
        assert!(diags.is_empty(), "{diags:?}");
    }

    #[test]
    fn unknown_hook_names_are_diagnostics() {
        let (tmp, manifest) = write_project(
            "badstatname",
            valid_battle(),
            Some(
                r#"Ruleset(
                    stats: ["attack"],
                    effects: [Effect(id: "x", kind: Move, hooks: [
                        Hook(on: "DamagingHit", do: [Boost(stat: "speed", stages: 1, target: Source)]),
                    ])],
                )"#,
            ),
        );
        let diags = battle_diagnostics(&manifest, &tmp.0.join("proj"));
        assert!(
            diags
                .iter()
                .any(|d| d.contains("battle.rules") && d.contains("speed")),
            "{diags:?}"
        );

        let (tmp, manifest) = write_project(
            "badevent",
            valid_battle(),
            Some(r#"Ruleset(effects: [Effect(id: "x", kind: Move, hooks: [Hook(on: "OnHit")])])"#),
        );
        let diags = battle_diagnostics(&manifest, &tmp.0.join("proj"));
        assert!(
            diags
                .iter()
                .any(|d| d.contains("battle.rules") && d.contains("OnHit")),
            "{diags:?}"
        );

        let (tmp, manifest) = write_project(
            "badtype",
            valid_battle(),
            Some(
                r#"Ruleset(types: ["fire"], type_chart: [(atk: "fire", def: "grass", mult: [2, 1])])"#,
            ),
        );
        let diags = battle_diagnostics(&manifest, &tmp.0.join("proj"));
        assert!(
            diags
                .iter()
                .any(|d| d.contains("battle.rules") && d.contains("grass")),
            "{diags:?}"
        );
    }

    // ── Deep check 2.0 tests ────────────────────────────────────────────────

    #[test]
    fn deep_check_validates_record_schema_and_foreign_keys() {
        let mut battle = valid_battle();
        battle["party"]["starting"] = serde_json::json!(["aria", "ghost_hero"]);
        battle["items"]["starting"] = serde_json::json!({ "missing_potion": 1 });
        let (tmp, _) = write_project("deep-fk", battle, None);
        let root = tmp.0.join("proj");

        for d in ["heroes", "monsters", "spells", "items", "encounters"] {
            fs::create_dir_all(root.join("data").join(d)).unwrap();
        }
        // Aria is missing required `name` and has string `hp` instead of number,
        // plus references nonexistent skill `meteor`.
        fs::write(
            root.join("data/heroes/aria.json"),
            r#"{ "id": "aria", "hp": "not-a-number", "skills": ["meteor"] }"#,
        )
        .unwrap();
        // Encounter references nonexistent enemy `dragon`.
        fs::write(
            root.join("data/encounters/pack.json"),
            r#"{ "id": "pack", "name": "Pack", "enemies": ["dragon"] }"#,
        )
        .unwrap();

        let diags = diagnose(&root).unwrap();
        let all: Vec<&String> = diags.all().collect();
        assert!(
            all.iter()
                .any(|d| d.contains("missing required field 'name'")),
            "{all:?}"
        );
        assert!(
            all.iter()
                .any(|d| d.contains("field 'hp' expected type 'number'")),
            "{all:?}"
        );
        assert!(
            all.iter()
                .any(|d| d.contains("nonexistent skill id 'meteor'")),
            "{all:?}"
        );
        assert!(
            all.iter()
                .any(|d| d.contains("nonexistent enemy id 'dragon'")),
            "{all:?}"
        );
        assert!(
            all.iter()
                .any(|d| d.contains("battle.party.starting") && d.contains("ghost_hero")),
            "{all:?}"
        );
        assert!(
            all.iter()
                .any(|d| d.contains("battle.items.starting") && d.contains("missing_potion")),
            "{all:?}"
        );

        // Explicit `"id": null` and fractional values on `"int"` / `"integer"`
        // schema fields MUST be rejected!
        let int_schema = RichTableSchema {
            id: "stats_test".into(),
            dir: "heroes".into(),
            id_field: "id".into(),
            fields: vec![
                RichFieldSchema {
                    key: "id".into(),
                    field_type: Some("string".into()),
                    required: true,
                    options: vec![],
                },
                RichFieldSchema {
                    key: "level".into(),
                    field_type: Some("int".into()),
                    required: true,
                    options: vec![],
                },
            ],
        };
        let mut rec_errs = Vec::new();
        let mut rec_warns = Vec::new();
        validate_record_value(
            &int_schema,
            "hero1",
            &serde_json::json!({ "id": null, "level": 1.5 }),
            &mut rec_errs,
            &mut rec_warns,
        );
        assert!(
            rec_errs
                .iter()
                .any(|e| e.contains("required field 'id' cannot be null")),
            "explicit null id must fail validation: {rec_errs:?}"
        );
        assert!(
            rec_errs
                .iter()
                .any(|e| e.contains("field 'level' expected type 'int', got fractional number")),
            "fractional number on int field must fail validation: {rec_errs:?}"
        );

        // Whereas omitted `"id"` (filename fallback) + integral `"level": 3` passes cleanly:
        rec_errs.clear();
        validate_record_value(
            &int_schema,
            "hero2",
            &serde_json::json!({ "level": 3 }),
            &mut rec_errs,
            &mut rec_warns,
        );
        assert!(
            rec_errs.is_empty(),
            "omitted id + integral int field must pass: {rec_errs:?}"
        );
    }

    #[test]
    fn deep_check_validates_maps_warps_collision_encounters_and_sprites() {
        let (tmp, _) = write_project("deep-maps", valid_battle(), None);
        let root = tmp.0.join("proj");
        fs::create_dir_all(root.join("data/monsters")).unwrap();
        fs::write(
            root.join("data/monsters/slime.json"),
            r#"{"id":"slime","name":"Slime","hp":10}"#,
        )
        .unwrap();

        fs::create_dir_all(root.join("data/maps/Town")).unwrap();
        fs::create_dir_all(root.join("data/maps/Cave")).unwrap();
        let town_tmx = serde_json::json!({
            "width": 4, "height": 4, "tilewidth": 16, "tileheight": 16,
            "layers": [
                { "name": "ground", "width": 4, "height": 4, "data": vec![1; 16] },
                { "name": "collision", "width": 4, "height": 4, "data": vec![0; 16] }
            ],
            "tilesets": [
                { "firstgid": 1, "name": "tileset", "tilewidth": 16, "tileheight": 16, "tilecount": 1 }
            ]
        });
        // Cave has a solid tile at (1, 1) (index 5).
        let mut cave_col = vec![0; 16];
        cave_col[5] = 1;
        let cave_tmx = serde_json::json!({
            "width": 4, "height": 4, "tilewidth": 16, "tileheight": 16,
            "layers": [
                { "name": "ground", "width": 4, "height": 4, "data": vec![1; 16] },
                { "name": "collision", "width": 4, "height": 4, "data": cave_col }
            ],
            "tilesets": [
                { "firstgid": 1, "name": "tileset", "tilewidth": 16, "tileheight": 16, "tilecount": 1 }
            ]
        });
        fs::write(
            root.join("data/maps/Town/map.tmx.json"),
            serde_json::to_string(&town_tmx).unwrap(),
        )
        .unwrap();
        // Write a valid 16×16 PNG tileset for Town, leave Cave missing `tileset.png`,
        // and create BadTiles with a corrupt `tileset.png`!
        let mut valid_png = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut valid_png, 16, 16);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut writer = enc.write_header().unwrap();
            writer.write_image_data(&[0x40u8; 16 * 16 * 4]).unwrap();
        }
        fs::write(root.join("data/maps/Town/tileset.png"), &valid_png).unwrap();
        fs::write(
            root.join("data/maps/Cave/map.tmx.json"),
            serde_json::to_string(&cave_tmx).unwrap(),
        )
        .unwrap();
        fs::create_dir_all(root.join("data/maps/BadTiles")).unwrap();
        fs::write(
            root.join("data/maps/BadTiles/map.tmx.json"),
            serde_json::to_string(&town_tmx).unwrap(),
        )
        .unwrap();
        fs::write(
            root.join("data/maps/BadTiles/tileset.png"),
            b"corrupt-not-a-png",
        )
        .unwrap();

        let town_objects = serde_json::json!({
            "npcs": [
                { "id": 1, "name": "Elder", "x": 1, "y": 1, "sprite": "overworld/elder/sheet.png" }
            ],
            "warps": [
                { "x": 0, "y": 0, "dest_map": "Nowhere", "dest_x": 0, "dest_y": 0 },
                { "x": 1, "y": 0, "dest_map": "Cave", "dest_x": 9, "dest_y": 9 },
                { "x": 2, "y": 0, "dest_map": "Cave", "dest_x": 1, "dest_y": 1 }
            ],
            "encounters": {
                "rate": 25,
                "zones": [
                    { "x": 0, "y": 0, "w": 2, "h": 2, "table": [{ "id": "unicorn", "weight": 10 }] }
                ]
            }
        });
        fs::write(
            root.join("data/maps/Town/objects.json"),
            serde_json::to_string(&town_objects).unwrap(),
        )
        .unwrap();

        let diags = diagnose(&root).unwrap();
        let all: Vec<&String> = diags.all().collect();
        assert!(
            all.iter()
                .any(|d| d.contains("targets nonexistent map 'Nowhere'")),
            "{all:?}"
        );
        assert!(
            all.iter().any(|d| d.contains("outside destination bounds")),
            "{all:?}"
        );
        assert!(
            all.iter().any(|d| d.contains("blocked by collision")),
            "{all:?}"
        );
        assert!(
            all.iter()
                .any(|d| d.contains("missing sprite 'overworld/elder/sheet.png'")),
            "{all:?}"
        );
        assert!(
            all.iter()
                .any(|d| d.contains("unknown enemy/encounter id 'unicorn'")),
            "{all:?}"
        );
        assert!(
            !all.iter()
                .any(|d| d.contains("map 'Town'") && d.contains("tileset")),
            "valid 16x16 Town/tileset.png must pass: {all:?}"
        );
        assert!(
            all.iter()
                .any(|d| d.contains("map 'Cave': missing required tileset")),
            "missing Cave/tileset.png must fail check: {all:?}"
        );
        assert!(
            all.iter()
                .any(|d| d.contains("map 'BadTiles'") && d.contains("invalid tileset.png")),
            "corrupt BadTiles/tileset.png must fail check: {all:?}"
        );
    }

    #[test]
    fn deep_check_scans_scene_ast_calls() {
        let (tmp, _) = write_project("deep-scenes", valid_battle(), None);
        let root = tmp.0.join("proj");
        for (dir, file, body) in [
            ("monsters", "slime.json", r#"{"id":"slime","name":"Slime"}"#),
            (
                "items",
                "potion.json",
                r#"{"id":"potion","name":"Potion","healHp":20}"#,
            ),
            (
                "audio/music",
                "town.json",
                r#"{"id":"TownTheme","kind":"music","channels":[]}"#,
            ),
            (
                "audio/music",
                "loops.json",
                r#"{"id":"NestedLoopsTheme","kind":"music","channels":[]}"#,
            ),
            ("audio/music", "overworld.ogg", "OggS"),
            ("audio", "loops.json", r#"{"music/overworld": 1.5}"#),
        ] {
            let p = root.join("data").join(dir);
            fs::create_dir_all(&p).unwrap();
            fs::write(p.join(file), body).unwrap();
        }
        fs::create_dir_all(root.join("assets/scenes")).unwrap();
        fs::write(
            root.join("assets/scenes/main.scene"),
            "game_scene Main {\n    @storyline(\"startBattle\") {\n        @speaker(\"Narrator\") { \"Custom battle wrapper\" }\n    }\n    @storylines {\n        startBattle(\"subroutine_not_an_enemy\")\n        result = game.startBattle(\"missing_boss\")\n        openShop([\"potion\", \"missing_sword\"])\n        @command(\"playMusic\", \"TownTheme\")\n        @command(\"playMusic\", \"music/overworld\")\n        @command(\"playMusic\", \"town\")\n        @command(\"playMusic\", \"overworld\")\n        @command(\"playMusic\", \"loops\")\n        @command(\"playSound\", \"MissingSfx\")\n    }\n}\n",
        )
        .unwrap();

        let diags = diagnose(&root).unwrap();
        let all: Vec<&String> = diags.all().collect();
        let combined = format!("{:?} {:?}", all, diags.warnings);
        assert!(
            !combined.contains("subroutine_not_an_enemy"),
            "calls to sibling @storyline(\"startBattle\") must not be checked as host startBattle: {combined}"
        );
        assert!(
            all.iter().any(|d| d.contains("missing_boss")),
            "startBattle missing enemy detected: {all:?}"
        );
        assert!(
            all.iter().any(|d| d.contains("missing_sword")),
            "openShop missing item detected: {all:?}"
        );
        assert!(
            !combined.contains("\"TownTheme\"") && !combined.contains("\"music/overworld\""),
            "valid runtime IDs TownTheme and music/overworld must pass: {combined}"
        );
        assert!(
            combined.contains("'town'"),
            "bare JSON filename stem 'town' (vs declared id 'TownTheme') must be flagged: {combined}"
        );
        assert!(
            combined.contains("'overworld'"),
            "bare OGG stem 'overworld' (vs 'music/overworld') must be flagged: {combined}"
        );
        assert!(
            combined.contains("'loops'"),
            "loops.json metadata file must never register as a playable track: {combined}"
        );
        let mut probe_diags = Vec::new();
        let (_, discovered_audio) = discover_audio_tracks(&diags.manifest, &root, &mut probe_diags);
        assert!(
            probe_diags.is_empty(),
            "valid tracks must emit no audio diags: {probe_diags:?}"
        );
        assert!(
            discovered_audio.contains("NestedLoopsTheme"),
            "nested data/audio/music/loops.json must still be discovered as a valid track: {discovered_audio:?}"
        );
        assert!(
            combined.contains("MissingSfx"),
            "playSound missing sfx detected: {combined}"
        );

        // Extensionless NPC sprite IDs resolved via `gfx/overworld/<id>.png`
        // (matching `RunnerGame`'s `walk_sheet_candidates`) must pass `dotzuki check`!
        let map_dir = root.join("data/maps/Town");
        fs::create_dir_all(&map_dir).unwrap();
        fs::write(
            map_dir.join("objects.json"),
            r#"{"npcs":[{"id":1,"name":"Guide","x":1,"y":1,"sprite":"guide"}]}"#,
        )
        .unwrap();
        let overworld_gfx = root.join("gfx/overworld");
        fs::create_dir_all(&overworld_gfx).unwrap();
        fs::write(overworld_gfx.join("guide.png"), b"\x89PNG").unwrap();
        let diags_with_npc = diagnose(&root).unwrap();
        assert!(
            !diags_with_npc
                .map_diags
                .iter()
                .any(|d| d.contains("missing sprite 'guide'")),
            "extensionless sprite 'guide' at gfx/overworld/guide.png must pass: {:?}",
            diags_with_npc.map_diags
        );

        // An invalid chiptune JSON file (missing required TrackDef fields or malformed JSON)
        // must be reported by `dotzuki check` and poison the chiptune library discovery
        // identically to `RunnerAudio::load_library` (while keeping modern file tracks).
        fs::write(
            root.join("data/audio/music/broken.json"),
            r#"{"id":"FakeTrack"}"#,
        )
        .unwrap();
        let poisoned = diagnose(&root).unwrap();
        let poisoned_all: Vec<&String> = poisoned.all().collect();
        assert!(
            poisoned_all
                .iter()
                .any(|d| d.contains("music/broken.json")
                    && d.contains("invalid chiptune TrackDef JSON")),
            "invalid TrackDef schema must emit diagnostic naming offending file: {poisoned_all:?}"
        );
        let mut poisoned_probe = Vec::new();
        let (_, poisoned_tracks) =
            discover_audio_tracks(&poisoned.manifest, &root, &mut poisoned_probe);
        assert!(!poisoned_probe.is_empty());
        assert!(
            !poisoned_tracks.contains("FakeTrack") && !poisoned_tracks.contains("TownTheme"),
            "poisoned chiptune library must not mark chiptune IDs as playable: {poisoned_tracks:?}"
        );
        assert!(
            poisoned_tracks.contains("music/overworld"),
            "modern OGG track must remain discoverable alongside chiptune error"
        );
        fs::remove_file(root.join("data/audio/music/broken.json")).unwrap();

        // An encounter zone with `x = 1, w = i32::MAX` must NOT overflow/panic in
        // `dotzuki check` and must emit a clear diagnostic instead.
        let town_tmx = serde_json::json!({
            "width": 4, "height": 4, "tilewidth": 16, "tileheight": 16,
            "layers": [
                { "name": "ground", "width": 4, "height": 4, "data": vec![1; 16] },
                { "name": "collision", "width": 4, "height": 4, "data": vec![0; 16] }
            ],
            "tilesets": [
                { "firstgid": 1, "name": "tileset", "tilewidth": 16, "tileheight": 16, "tilecount": 1 }
            ]
        });
        fs::write(
            map_dir.join("map.tmx.json"),
            serde_json::to_string(&town_tmx).unwrap(),
        )
        .unwrap();
        fs::write(
            map_dir.join("objects.json"),
            format!(
                r#"{{"npcs":[],"encounters":{{"rate":10,"zones":[{{"x":1,"y":0,"w":{},"h":2,"table":[{{"id":"slime","weight":1}}]}}]}}}}"#,
                i32::MAX
            ),
        )
        .unwrap();
        let overflow_diags = diagnose(&root).unwrap();
        assert!(
            overflow_diags
                .map_diags
                .iter()
                .any(|d| d.contains("overflows 32-bit tile coordinate bounds")),
            "x + w > i32::MAX encounter zone must emit overflow diagnostic without panicking: {:?}",
            overflow_diags.map_diags
        );

        // `warpTo` with fractional (`1.5`), negative (`-(2)` / `-1`), or `> 255` (`300`)
        // coordinates must fail static validation even on an in-bounds map!
        let large_tmx = serde_json::json!({
            "width": 400, "height": 400, "tilewidth": 16, "tileheight": 16,
            "layers": [
                { "name": "ground", "width": 400, "height": 400, "data": vec![1; 400 * 400] },
                { "name": "collision", "width": 400, "height": 400, "data": vec![0; 400 * 400] }
            ],
            "tilesets": [
                { "firstgid": 1, "name": "tileset", "tilewidth": 16, "tileheight": 16, "tilecount": 1 }
            ]
        });
        fs::write(
            map_dir.join("map.tmx.json"),
            serde_json::to_string(&large_tmx).unwrap(),
        )
        .unwrap();
        fs::write(map_dir.join("objects.json"), r#"{"npcs":[]}"#).unwrap();
        fs::write(
            root.join("assets/scenes/warp_bad.scene"),
            "game_scene WarpBad {\n  @storylines {\n    warpTo(\"Town\", 1.5, 2)\n    warpTo(\"Town\", -(2), 300)\n  }\n}\n",
        )
        .unwrap();
        let warp_diags = diagnose(&root).unwrap();
        let warp_all: Vec<&String> = warp_diags.all().collect();
        assert!(
            warp_all
                .iter()
                .any(|d| d.contains("warpTo x coordinate 1.5 must be an integer in 0..=255")),
            "fractional warpTo x must be rejected: {warp_all:?}"
        );
        assert!(
            warp_all
                .iter()
                .any(|d| d.contains("warpTo x coordinate -2 must be an integer in 0..=255")),
            "negative unary-op warpTo x must be rejected: {warp_all:?}"
        );
        assert!(
            warp_all
                .iter()
                .any(|d| d.contains("warpTo y coordinate 300 must be an integer in 0..=255")),
            "out-of-u8-range warpTo y must be rejected even on 400x400 map: {warp_all:?}"
        );

        // When `game.entryMap` is explicitly configured to a backdrop-only map
        // directory (`source.png` without `map.tmx.json`) and no playable maps
        // exist yet, `dotzuki check` MUST still report the missing `map.tmx.json`!
        let bd_tmp = TestDir::new("backdrop-only-entry-map");
        let bd_root = bd_tmp.0.join("proj");
        fs::create_dir_all(bd_root.join("data/maps/BackdropTown")).unwrap();
        fs::create_dir_all(bd_root.join("assets/scenes")).unwrap();
        fs::write(
            bd_root.join(".dotzuki-editor.json"),
            r#"{"name":"BackdropEntry","dataRoot":"./data","activities":[{"id":"maps","type":"map","enabled":true,"config":{"mapsDir":"maps"}}],"game":{"entryMap":"BackdropTown","scenesDir":"assets/scenes"}}"#,
        )
        .unwrap();
        fs::write(
            bd_root.join("data/maps/BackdropTown/source.png"),
            b"\x89PNG",
        )
        .unwrap();
        fs::write(
            bd_root.join("assets/scenes/main.scene"),
            "game_scene Main { @storylines {} }\n",
        )
        .unwrap();
        let bd_diags = diagnose(&bd_root).unwrap();
        assert!(
            bd_diags
                .map_diags
                .iter()
                .any(|d| d.contains("game.entryMap 'BackdropTown'")),
            "expected game.entryMap diagnostic when only backdrop source.png exists: {:?}",
            bd_diags.map_diags
        );

        // Combatant `learnset` skill references MUST be validated for both
        // array (`[{"level": 3, "skill": "..."}]`) and object (`{"4": ["..."]}`) formats!
        let ls_tmp = TestDir::new("learnset-fk-check");
        let ls_root = ls_tmp.0.join("proj");
        fs::create_dir_all(ls_root.join("data/heroes")).unwrap();
        fs::create_dir_all(ls_root.join("data/monsters")).unwrap();
        fs::create_dir_all(ls_root.join("data/spells")).unwrap();
        fs::create_dir_all(ls_root.join("assets/scenes")).unwrap();
        fs::write(
            ls_root.join(".dotzuki-editor.json"),
            r#"{"name":"LearnsetCheck","dataRoot":"./data","activities":[{"id":"data","type":"data","enabled":true,"config":{"tables":[{"id":"heroes","dir":"heroes","fields":[]},{"id":"monsters","dir":"monsters","fields":[]},{"id":"spells","dir":"spells","fields":[]}]}}],"game":{"scenesDir":"assets/scenes"},"battle":{"party":{"table":"heroes"},"enemies":{"table":"monsters"},"skills":{"table":"spells"}}}"#,
        )
        .unwrap();
        fs::write(
            ls_root.join("assets/scenes/main.scene"),
            "game_scene Main { @storyline(\"main\") { @say(\"\") { \"hi\" } } }\n",
        )
        .unwrap();
        fs::write(
            ls_root.join("data/spells/slash.json"),
            r#"{"id":"slash","name":"Slash","power":20}"#,
        )
        .unwrap();
        fs::write(
            ls_root.join("data/heroes/aria.json"),
            r#"{"id":"aria","name":"Aria","skills":["slash"],"learnset":[{"level":3,"skill":"ghost_move"}]}"#,
        )
        .unwrap();
        fs::write(
            ls_root.join("data/monsters/imp.json"),
            r#"{"id":"imp","name":"Imp","skills":["slash"],"learnset":{"4":["phantom_bolt"]}}"#,
        )
        .unwrap();
        let ls_diags = diagnose_with_options(&ls_root, true).unwrap();
        assert!(
            ls_diags
                .data_diags
                .iter()
                .any(|d| d.contains("ghost_move") && d.contains("aria")),
            "expected missing array-format learnset skill diagnostic, got: {:?}",
            ls_diags.data_diags
        );
        assert!(
            ls_diags
                .data_diags
                .iter()
                .any(|d| d.contains("phantom_bolt") && d.contains("imp")),
            "expected missing object-format learnset skill diagnostic, got: {:?}",
            ls_diags.data_diags
        );

        // Non-square tile dimensions (e.g. 16x8 with a matching 16x8 tileset.png)
        // must be rejected by `dotzuki check` because `RuntimeMap::check_square_tiles`
        // refuses to render non-square tiles at runtime!
        let ns_dir = tempfile::tempdir().unwrap();
        let ns_root = ns_dir.path();
        fs::create_dir_all(ns_root.join("data/maps/RectMap")).unwrap();
        fs::create_dir_all(ns_root.join("assets/scenes")).unwrap();
        fs::write(
            ns_root.join(".dotzuki-editor.json"),
            r#"{"name":"NonSquareCheck","dataRoot":"./data","activities":[{"id":"maps","type":"map","enabled":true,"config":{"mapsDir":"maps"}}],"game":{"entryMap":"RectMap","scenesDir":"assets/scenes"}}"#,
        )
        .unwrap();
        fs::write(
            ns_root.join("assets/scenes/main.scene"),
            "game_scene Main { @storyline(\"main\") { @say(\"\") { \"hi\" } } }\n",
        )
        .unwrap();
        fs::write(
            ns_root.join("data/maps/RectMap/map.tmx.json"),
            r#"{"width":2,"height":2,"tilewidth":16,"tileheight":8,"layers":[{"name":"Ground","type":"tilelayer","width":2,"height":2,"data":[1,1,1,1]}],"tilesets":[{"firstgid":1,"name":"tileset","tilewidth":16,"tileheight":8,"tilecount":1}]}"#,
        )
        .unwrap();
        let mut png_bytes = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut png_bytes, 16, 8);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut writer = enc.write_header().unwrap();
            writer.write_image_data(&vec![255u8; 16 * 8 * 4]).unwrap();
        }
        fs::write(ns_root.join("data/maps/RectMap/tileset.png"), png_bytes).unwrap();
        let ns_diags = diagnose_with_options(ns_root, false).unwrap();
        assert!(
            ns_diags
                .map_diags
                .iter()
                .any(|d| d.contains("RectMap") && d.contains("16x8") && d.contains("non-square")),
            "expected non-square tile dimension diagnostic, got: {:?}",
            ns_diags.map_diags
        );

        // Layers missing `data`, missing `width`/`height`, or carrying a non-array
        // `data` value must also fail `dotzuki check` against the runtime TMX schema!
        for (case_name, bad_tmx) in [
            (
                "missing-data",
                r#"{"width":2,"height":2,"tilewidth":16,"tileheight":16,"layers":[{"name":"Ground","width":2,"height":2}],"tilesets":[{"firstgid":1,"name":"tileset","tilewidth":16,"tileheight":16,"tilecount":1}]}"#,
            ),
            (
                "string-data",
                r#"{"width":2,"height":2,"tilewidth":16,"tileheight":16,"layers":[{"name":"Ground","width":2,"height":2,"data":"not-an-array"}],"tilesets":[{"firstgid":1,"name":"tileset","tilewidth":16,"tileheight":16,"tilecount":1}]}"#,
            ),
            (
                "missing-layer-dims",
                r#"{"width":2,"height":2,"tilewidth":16,"tileheight":16,"layers":[{"name":"Ground","data":[1,1,1,1]}],"tilesets":[{"firstgid":1,"name":"tileset","tilewidth":16,"tileheight":16,"tilecount":1}]}"#,
            ),
        ] {
            let bad_dir = tempfile::tempdir().unwrap();
            let bad_root = bad_dir.path();
            fs::create_dir_all(bad_root.join("data/maps/BrokenLayer")).unwrap();
            fs::create_dir_all(bad_root.join("assets/scenes")).unwrap();
            fs::write(
                bad_root.join(".dotzuki-editor.json"),
                r#"{"name":"SchemaCheck","dataRoot":"./data","activities":[{"id":"maps","type":"map","enabled":true,"config":{"mapsDir":"maps"}}],"game":{"entryMap":"BrokenLayer","scenesDir":"assets/scenes"}}"#,
            )
            .unwrap();
            fs::write(
                bad_root.join("assets/scenes/main.scene"),
                "game_scene Main { @storyline(\"main\") { @say(\"\") { \"hi\" } } }\n",
            )
            .unwrap();
            fs::write(bad_root.join("data/maps/BrokenLayer/map.tmx.json"), bad_tmx).unwrap();
            let mut sq_png = Vec::new();
            {
                let mut enc = png::Encoder::new(&mut sq_png, 16, 16);
                enc.set_color(png::ColorType::Rgba);
                enc.set_depth(png::BitDepth::Eight);
                let mut writer = enc.write_header().unwrap();
                writer.write_image_data(&vec![255u8; 16 * 16 * 4]).unwrap();
            }
            fs::write(bad_root.join("data/maps/BrokenLayer/tileset.png"), sq_png).unwrap();
            let bad_diags = diagnose_with_options(bad_root, false).unwrap();
            assert!(
                bad_diags
                    .map_diags
                    .iter()
                    .any(|d| d.contains("BrokenLayer") && d.contains("invalid TMX schema")),
                "case `{case_name}` must fail TMX schema check, got: {:?}",
                bad_diags.map_diags
            );
        }

        // `check_scene_in_project` must allow repairing one broken `.scene` file even
        // when an unrelated `.scene` or `.gui` file in the project is broken, while
        // still rejecting syntax errors in the edited file or breaking an `@import` consumer!
        let mcp_dir = tempfile::tempdir().unwrap();
        let mcp_root = mcp_dir.path();
        fs::create_dir_all(mcp_root.join("assets/scenes")).unwrap();
        fs::create_dir_all(mcp_root.join("assets/ui")).unwrap();
        let mcp_manifest_json = r#"{"name":"McpRepair","dataRoot":"./data","activities":[{"id":"ui","type":"ui","enabled":true,"config":{"guiRoot":"assets/ui"}}],"game":{"scenesDir":"assets/scenes"}}"#;
        fs::write(mcp_root.join(".dotzuki-editor.json"), mcp_manifest_json).unwrap();
        let mcp_manifest: Manifest = serde_json::from_str(mcp_manifest_json).unwrap();

        let scene_a = mcp_root.join("assets/scenes/SceneA.scene");
        let scene_b = mcp_root.join("assets/scenes/SceneB.scene");
        let broken_gui = mcp_root.join("assets/ui/Broken.gui");
        fs::write(&scene_a, "game_scene SceneA { UNCLOSED").unwrap();
        fs::write(&scene_b, "game_scene SceneB { ALSO_BROKEN").unwrap();
        fs::write(&broken_gui, "screen BrokenGui { INVALID_WIDGET(").unwrap();

        // 1. Repairing SceneA with valid DSL succeeds despite SceneB and Broken.gui failing!
        let valid_a = "game_scene SceneA {\n  @storyline(\"main\") {\n    @say(\"\") { \"Repaired A!\" }\n  }\n}\n";
        let repair_diags = check_scene_in_project(mcp_root, &mcp_manifest, &scene_a, valid_a);
        assert!(
            repair_diags.is_empty(),
            "repairing SceneA must succeed despite unrelated broken files, got: {repair_diags:?}"
        );

        // 2. Writing invalid syntax to SceneA is still rejected even though SceneA was already broken!
        let still_bad = check_scene_in_project(
            mcp_root,
            &mcp_manifest,
            &scene_a,
            "game_scene SceneA { UNCLOSED",
        );
        assert!(
            !still_bad.is_empty(),
            "invalid target scene content must still be rejected"
        );

        // 3. `@import` parent traversal escaping above the project root MUST fail
        //    `diagnose_with_options` and `check_scene_in_project` just like `LoadedProject`!
        let escape_tmp = tempfile::tempdir().unwrap();
        let demo_root = escape_tmp.path().join("demo");
        fs::create_dir_all(demo_root.join("data/maps/Hometown")).unwrap();
        fs::create_dir_all(demo_root.join("assets/scenes")).unwrap();
        let demo_manifest_json = r#"{"name":"Demo","dataRoot":"./data","activities":[{"id":"maps","type":"map","enabled":true,"config":{"mapsDir":"maps"}},{"id":"scripts","type":"script","enabled":true,"config":{"scriptsDir":"maps"}}],"game":{"scenesDir":"assets/scenes"}}"#;
        fs::write(demo_root.join(".dotzuki-editor.json"), demo_manifest_json).unwrap();
        fs::write(
            demo_root.join("data/maps/Hometown/common.scene"),
            "game_scene Common {\n  @storyline(\"helper\") { heal() }\n}\n",
        )
        .unwrap();
        let escaping_scene = "@import \"../../../../demo/data/maps/Hometown/common.scene\"\ngame_scene Hometown {\n  @storylines { helper() }\n}\n";
        let hometown_scene_path = demo_root.join("data/maps/Hometown/script.scene");
        fs::write(&hometown_scene_path, escaping_scene).unwrap();
        let escape_diags = diagnose_with_options(&demo_root, false).unwrap();
        assert!(
            escape_diags
                .report
                .diagnostics
                .iter()
                .any(|d| d.contains("@import") && d.contains("not found")),
            "project-root-escaping @import must fail dotzuki check, got: {:?}",
            escape_diags.report.diagnostics
        );
        let demo_manifest: Manifest = serde_json::from_str(demo_manifest_json).unwrap();
        let mcp_escape_diags = check_scene_in_project(
            &demo_root,
            &demo_manifest,
            &hometown_scene_path,
            escaping_scene,
        );
        assert!(
            mcp_escape_diags
                .iter()
                .any(|d| d.contains("@import") && d.contains("not found")),
            "project-root-escaping @import must fail check_scene_in_project, got: {mcp_escape_diags:?}"
        );

        // 4. Mapless dialogue-only project with `warpTo("Missing", 1, 1)` MUST fail under `--strict`!
        let mapless_tmp = tempfile::tempdir().unwrap();
        let mapless_root = mapless_tmp.path();
        fs::create_dir_all(mapless_root.join("assets/scenes")).unwrap();
        fs::write(
            mapless_root.join(".dotzuki-editor.json"),
            r#"{"name":"MaplessStrict","dataRoot":"./data","activities":[],"game":{"scenesDir":"assets/scenes"}}"#,
        )
        .unwrap();
        fs::write(
            mapless_root.join("assets/scenes/main.scene"),
            "game_scene Main {\n  @storylines {\n    warpTo(\"Missing\", 1, 1)\n  }\n}\n",
        )
        .unwrap();
        let mapless_strict = diagnose_with_options(mapless_root, true).unwrap();
        assert!(
            mapless_strict
                .scene_diags
                .iter()
                .any(|d| d.contains("warpTo(\"Missing\"") && d.contains("nonexistent map")),
            "strict check on mapless project must reject warpTo('Missing', ...), got: {:?}",
            mapless_strict.scene_diags
        );

        // 5. Exact map identifier lookup semantics + bounded TMX collision allocation +
        //    fallback GUI root discovery (`title-screen.guiRoot` and default `assets/ui`).
        let exact_tmp = tempfile::tempdir().unwrap();
        let exact_root = exact_tmp.path();
        fs::create_dir_all(exact_root.join("assets/scenes")).unwrap();
        fs::create_dir_all(exact_root.join("assets/ui")).unwrap();
        fs::create_dir_all(exact_root.join("data/maps/Hometown")).unwrap();
        fs::create_dir_all(exact_root.join("data/maps/HugeMap")).unwrap();
        fs::write(
            exact_root.join("assets/scenes/main.scene"),
            "game_scene Main {\n  @storylines {\n    @say(\"\") { \"Hi\" }\n  }\n}\n",
        )
        .unwrap();
        // No `ui` or `title-screen` activity in manifest -> `assets/ui` fallback must still be checked!
        fs::write(
            exact_root.join("assets/ui/BrokenFallback.gui"),
            "screen BrokenFallback { INVALID_WIDGET(",
        )
        .unwrap();
        // Valid 2x2 Hometown TMX + 16x16 PNG tileset + warps with whitespace-padded `dest_map`.
        fs::write(
            exact_root.join("data/maps/Hometown/map.tmx.json"),
            r#"{"width":2,"height":2,"tilewidth":16,"tileheight":16,"layers":[{"name":"ground","type":"tilelayer","width":2,"height":2,"data":[1,1,1,1]},{"name":"collision","type":"tilelayer","width":2,"height":2,"data":[0,0,0,0]}],"tilesets":[{"firstgid":1,"name":"ts","tilewidth":16,"tileheight":16,"tilecount":1}]}"#,
        )
        .unwrap();
        let mut ts_png = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut ts_png, 16, 16);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            enc.write_header()
                .unwrap()
                .write_image_data(&vec![100u8; 16 * 16 * 4])
                .unwrap();
        }
        fs::write(exact_root.join("data/maps/Hometown/tileset.png"), &ts_png).unwrap();
        fs::write(
            exact_root.join("data/maps/Hometown/objects.json"),
            r#"{"warps":[{"x":0,"y":0,"dest_map":" Hometown ","dest_x":1,"dest_y":1},{"x":1,"y":0,"dest_map":"   ","dest_x":1,"dest_y":1},{"x":0,"y":1,"dest_map":"","dest_x":0,"dest_y":0}]}"#,
        )
        .unwrap();
        // Malformed 65535x65535 TMX with empty layers must fail cleanly without allocating ~4 GiB!
        fs::write(
            exact_root.join("data/maps/HugeMap/map.tmx.json"),
            r#"{"width":65535,"height":65535,"tilewidth":16,"tileheight":16,"layers":[],"tilesets":[]}"#,
        )
        .unwrap();
        fs::write(
            exact_root.join(".dotzuki-editor.json"),
            r#"{"name":"ExactMapAndFallbackGui","dataRoot":"./data","activities":[{"id":"maps","type":"map","enabled":true,"config":{"mapsDir":"maps"}}],"game":{"entryMap":" Hometown ","scenesDir":"assets/scenes"}}"#,
        )
        .unwrap();

        let exact_diags = diagnose_with_options(exact_root, true).unwrap();
        assert!(
            exact_diags
                .report
                .diagnostics
                .iter()
                .any(|d| d.contains("BrokenFallback.gui")),
            "default assets/ui fallback GUI root must be checked even without a ui activity, got: {:?}",
            exact_diags.report.diagnostics
        );
        assert!(
            exact_diags
                .map_diags
                .iter()
                .any(|d| d.contains("game.entryMap ' Hometown '")),
            "whitespace-padded game.entryMap must fail check matching LoadedProject::entry_map, got: {:?}",
            exact_diags.map_diags
        );
        assert!(
            exact_diags
                .map_diags
                .iter()
                .any(|d| d.contains("targets nonexistent map ' Hometown '")),
            "whitespace-padded warp.dest_map must fail check matching runtime warp lookup, got: {:?}",
            exact_diags.map_diags
        );
        assert!(
            exact_diags
                .map_diags
                .iter()
                .any(|d| d.contains("targets nonexistent map '   '")),
            "whitespace-only warp.dest_map must fail check matching runtime `!dest_map.is_empty()`, got: {:?}",
            exact_diags.map_diags
        );
        assert!(
            exact_diags
                .map_diags
                .iter()
                .any(|d| d.contains("HugeMap") && d.contains("invalid or oversized dimensions 65535x65535")),
            "65535x65535 TMX must be rejected by cell budget before allocating collision grid, got: {:?}",
            exact_diags.map_diags
        );
    }
}
