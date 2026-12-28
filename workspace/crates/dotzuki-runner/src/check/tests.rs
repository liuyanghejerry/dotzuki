#[cfg(test)]
mod tests {
    use super::*;
    use crate::vfs::MemoryFiles;

    #[test]
    fn diagnose_files_runs_purely_in_memory_without_disk_io() {
        let manifest = serde_json::json!({
            "name": "InMemoryGame",
            "dataRoot": "./data",
            "activities": [
                {
                    "id": "data",
                    "type": "data",
                    "config": {
                        "tables": [
                            { "id": "heroes", "dir": "heroes", "fields": ["name", "hp", "atk", "def", "spd", "mp"] },
                            { "id": "monsters", "dir": "monsters", "fields": ["name", "hp", "atk", "def", "spd", "mp"] },
                            { "id": "encounters", "dir": "encounters", "fields": ["name", "enemies"] }
                        ]
                    }
                }
            ],
            "game": { "scenesDir": "assets/scenes", "entryScene": "Main" },
            "battle": {
                "party": { "table": "heroes" },
                "enemies": { "table": "monsters" },
                "encounters": { "table": "encounters" },
                "stats": { "hp": "hp", "attack": "atk", "defense": "def", "speed": "spd" },
                "resource": "mp"
            }
        });

        let mut files = HashMap::new();
        files.insert(
            ".dotzuki-editor.json".to_string(),
            serde_json::to_vec(&manifest).unwrap(),
        );
        files.insert(
            "assets/scenes/Main.scene".to_string(),
            b"game_scene Main {\n  @storylines {\n    startBattle(\"slime-pack\")\n  }\n}\n"
                .to_vec(),
        );
        files.insert(
            "data/heroes/aria.json".to_string(),
            br#"{"id":"aria","name":"Aria","hp":50,"atk":12,"def":10,"spd":14,"mp":20}"#.to_vec(),
        );
        files.insert(
            "data/monsters/slime.json".to_string(),
            br#"{"id":"slime","name":"Slime","hp":30,"atk":8,"def":6,"spd":5,"mp":0}"#.to_vec(),
        );
        files.insert(
            "data/encounters/slime-pack.json".to_string(),
            br#"{"id":"slime-pack","name":"Slimes","enemies":["slime"]}"#.to_vec(),
        );
        files.insert(
            "data/rules.ron".to_string(),
            br#"Ruleset(stats:["hp","attack","defense","speed"], types:["Fire"], resources:["mp"], type_chart:[], effects:[])"#.to_vec(),
        );

        let mem = MemoryFiles::new(files.clone());
        let ok_diags = diagnose_files(&mem, true).unwrap();
        assert_eq!(
            ok_diags.total(),
            0,
            "expected clean check: {:?}",
            ok_diags.to_json_summary()
        );

        // Inject a broken encounter foreign key and broken scene battle reference in memory!
        files.insert(
            "data/encounters/slime-pack.json".to_string(),
            br#"{"id":"slime-pack","name":"Slimes","enemies":["missing-dragon"]}"#.to_vec(),
        );
        files.insert(
            "assets/scenes/Main.scene".to_string(),
            b"game_scene Main {\n  @storylines {\n    startBattle(\"ghost-encounter\")\n  }\n}\n"
                .to_vec(),
        );
        let broken_mem = MemoryFiles::new(files);
        let broken = diagnose_files(&broken_mem, true).unwrap();
        assert!(
            broken
                .data_diags
                .iter()
                .any(|d| d.contains("missing-dragon")),
            "expected foreign-key diagnostic, got {:?}",
            broken.data_diags
        );
        assert!(
            broken
                .scene_diags
                .iter()
                .any(|d| d.contains("ghost-encounter")),
            "expected scene cross-reference diagnostic, got {:?}",
            broken.scene_diags
        );
    }

    #[test]
    fn check_validates_manifest_theme_normalizes_scene_paths_and_requires_dot_extensions() {
        // 1. Unknown `game.theme` produces a blocking DSL/theme diagnostic (L6),
        //    configured `.hidden_scenes` directory is honored (L5), and a bare
        //    `"scene"` filename without a dot extension is ignored (L5).
        let manifest_json = serde_json::json!({
            "name": "ThemeAndPathCheck",
            "dataRoot": "./data",
            "activities": [],
            "game": {
                "scenesDir": ".hidden_scenes",
                "entryScene": "Intro",
                "theme": "missing_palette"
            }
        });
        let mut files = HashMap::new();
        files.insert(
            ".dotzuki-editor.json".to_string(),
            serde_json::to_vec(&manifest_json).unwrap(),
        );
        files.insert(
            ".hidden_scenes/Intro.scene".to_string(),
            b"game_scene Intro {\n  @theme twilight {\n    surface = \"#102030\"\n  }\n  @storylines {\n    @speaker(\"Guide\") {\n      \"Hi!\"\n    }\n  }\n}\n"
                .to_vec(),
        );
        // Bare `"scene"` filename (no `.` before `scene`) contains invalid DSL syntax;
        // `dsl_extension_in_dir` must NOT treat it as a `.scene` file!
        files.insert(
            ".hidden_scenes/scene".to_string(),
            b"THIS IS NOT A DSL FILE {{{{".to_vec(),
        );

        let mem = MemoryFiles::new(files.clone());
        let bad_theme = diagnose_files(&mem, false).unwrap();
        assert_eq!(bad_theme.report.diagnostics.len(), 1);
        assert!(
            bad_theme.report.diagnostics[0].contains("missing_palette")
                && bad_theme.report.diagnostics[0].contains("twilight"),
            "expected unknown game.theme diagnostic listing `twilight`, got {:?}",
            bad_theme.report.diagnostics
        );

        // Selecting `"twilight"` clears all diagnostics!
        let ok_manifest_json = serde_json::json!({
            "name": "ThemeAndPathCheck",
            "dataRoot": "./data",
            "activities": [],
            "game": {
                "scenesDir": ".hidden_scenes",
                "entryScene": "Intro",
                "theme": "twilight"
            }
        });
        files.insert(
            ".dotzuki-editor.json".to_string(),
            serde_json::to_vec(&ok_manifest_json).unwrap(),
        );
        let ok_mem = MemoryFiles::new(files);
        let ok_diag = diagnose_files(&ok_mem, false).unwrap();
        assert_eq!(ok_diag.total(), 0, "{:?}", ok_diag.to_json_summary());

        // 2. `check_scene_in_files` normalizes backslashes and `..` segments so an
        //    unnormalized target path replaces `.hidden_scenes/Intro.scene` in place
        //    instead of compiling a duplicate `game_scene Intro` (M11).
        let manifest: Manifest = serde_json::from_value(ok_manifest_json).unwrap();
        let draft_diags = check_scene_in_files(
            &ok_mem,
            &manifest,
            r".hidden_scenes\sub\..\Intro.scene",
            "game_scene Intro {\n  @storylines {\n    @speaker(\"Guide\") {\n      \"Updated draft!\"\n    }\n  }\n}\n",
        );
        assert!(
            draft_diags.is_empty(),
            "normalized target_rel must replace Intro.scene in place without duplicate-scene errors: {draft_diags:?}"
        );
    }
}
