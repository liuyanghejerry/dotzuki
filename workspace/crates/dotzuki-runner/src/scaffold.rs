//! Canonical zero-Rust project skeleton shared by `dotzuki new` (`dotzuki-cli`)
//! and `dotzuki-editor` (`dotzuki-web/pkg-node`).
//!
//! Pure data (zero filesystem I/O): returns the `.dotzuki-editor.json`
//! [`Manifest`], required directories, starter `assets/scenes/main.scene`, and
//! `README.md`.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::manifest::{Activity, GameSection, Manifest};

/// Minimal starter scene placed at `assets/scenes/main.scene`.
pub const DEFAULT_MAIN_SCENE: &str = r#"// main.scene — your game's first scene, written in the jrpg Game DSL.
// Scenes compile to JavaScript and run on the dotzuki-engine runtime; ask the
// in-editor AI assistant (✨) to sketch characters, quests and scenes for you.

game_scene Main {
    @storylines {
        @speaker("Guide") {
            "Welcome to your new JRPG project!"
            "Edit assets/scenes/main.scene to make it yours."
        }
    }
}
"#;

/// One UTF-8 file emitted by [`build_project_skeleton`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkeletonFile {
    pub path: String,
    pub content: String,
}

/// Optional customizations when generating the shared project skeleton.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkeletonOptions {
    pub name: String,
    #[serde(default = "default_data_root")]
    pub data_root: String,
    #[serde(default = "default_gfx_root")]
    pub gfx_root: String,
    #[serde(default)]
    pub tables: Value,
    #[serde(default)]
    pub map: Option<Value>,
    #[serde(default)]
    pub assets: Option<Value>,
    #[serde(default)]
    pub battle: Option<Value>,
    #[serde(default)]
    pub shop: Option<Value>,
    #[serde(default)]
    pub include_game_section: bool,
    #[serde(default)]
    pub creator: Option<String>,
    #[serde(default)]
    pub main_scene: Option<String>,
}

fn default_data_root() -> String {
    "./data".to_string()
}

fn default_gfx_root() -> String {
    "./gfx".to_string()
}

/// Pure output of [`build_project_skeleton`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectSkeleton {
    pub manifest: Manifest,
    pub config: Value,
    pub dirs: Vec<String>,
    pub files: Vec<SkeletonFile>,
}

/// The canonical 12-activity list written into `.dotzuki-editor.json`.
pub fn default_activities(
    tables: Value,
    map: Option<Value>,
    assets: Option<Value>,
) -> Vec<Activity> {
    let activity = |id: &str, kind: &str, label: &str, icon: &str, config: Value| Activity {
        id: id.to_string(),
        kind: kind.to_string(),
        label: label.to_string(),
        icon: icon.to_string(),
        enabled: true,
        config,
    };

    let mut map_cfg = map.unwrap_or_else(|| json!({ "mapsDir": "maps" }));
    if let Some(obj) = map_cfg.as_object_mut() {
        obj.entry("mapsDir")
            .or_insert_with(|| Value::String("maps".to_string()));
        obj.entry("objects")
            .or_insert_with(|| Value::String("objects.json".to_string()));
    }
    let tables_val = if tables.is_array() { tables } else { json!([]) };
    let assets_cfg = assets.unwrap_or_else(|| json!({ "roots": ["gfx"] }));

    vec![
        activity("maps", "map", "Maps", "map", map_cfg),
        activity(
            "story",
            "story",
            "Story",
            "book",
            json!({ "storiesDir": "stories", "scenesDir": "maps", "locales": ["en", "zh"] }),
        ),
        activity(
            "scripts",
            "script",
            "Scripts",
            "code",
            json!({ "scriptsDir": "maps", "extension": ".scene" }),
        ),
        activity(
            "data",
            "data",
            "Data",
            "database",
            json!({ "tables": tables_val }),
        ),
        activity(
            "characters",
            "character-sprite",
            "Characters",
            "user",
            json!({}),
        ),
        activity(
            "ui",
            "ui",
            "UI",
            "layout",
            json!({ "guiRoot": "assets/ui", "width": 320, "height": 240 }),
        ),
        activity(
            "title-screen",
            "title-screen",
            "Title Screen",
            "titlescreen",
            json!({
                "guiRoot": "assets/ui",
                "layoutFile": "title.gui",
                "bgImage": "gfx/title/background.png",
                "width": 320,
                "height": 240
            }),
        ),
        activity(
            "audio",
            "audio",
            "Audio",
            "audio",
            json!({ "audioDir": "audio", "musicSubdir": "music", "sfxSubdir": "sfx" }),
        ),
        activity("assets", "assets", "Assets", "image", assets_cfg),
        activity(
            "tiles",
            "tiles",
            "Tiles",
            "tiles",
            json!({ "tilesDir": "tiles", "tileSize": 16, "backdropMapsDir": "maps" }),
        ),
        activity("play", "play", "Play", "play", json!({})),
        activity("settings", "settings", "Settings", "settings", json!({})),
    ]
}

/// Build the README text for a newly scaffolded project.
pub fn skeleton_readme(title: &str, creator: &str) -> String {
    format!(
        r#"# {title}

A JRPG project created with {creator}.

## Layout

- `.dotzuki-editor.json` — editor project config (activities, data roots)
- `data/` — game data: maps, data tables, the shared tile library, the
  narrative bible (`data/stories/`)
- `gfx/` — graphics assets (tilesets, sprites)
- `assets/scenes/` — Game DSL scene scripts (`.scene`)

## Editing

Reopen this folder from the editor's welcome screen (**Open Project**), or
start the editor with `DOTZUKI_PROJECT_ROOT=<this folder>`.

## Checking

Run `dotzuki check <this folder>` to compile-check every DSL file in the project.
"#
    )
}

/// Build the canonical minimal zero-Rust project skeleton (manifest, dirs,
/// `assets/scenes/main.scene`, and `README.md`) without touching disk.
pub fn build_project_skeleton(opts: &SkeletonOptions) -> ProjectSkeleton {
    let data_root = if opts.data_root.trim().is_empty() {
        default_data_root()
    } else {
        opts.data_root.clone()
    };
    let gfx_root = if opts.gfx_root.trim().is_empty() {
        default_gfx_root()
    } else {
        opts.gfx_root.clone()
    };
    let activities = default_activities(opts.tables.clone(), opts.map.clone(), opts.assets.clone());
    let game = opts.include_game_section.then(|| GameSection {
        entry_scene: Some("main".to_string()),
        entry_map: None,
        scenes_dir: Some("assets/scenes".to_string()),
        ..GameSection::default()
    });
    let manifest = Manifest {
        name: opts.name.clone(),
        data_root: data_root.clone(),
        gfx_root: Some(gfx_root.clone()),
        activities,
        game,
        battle: None,
        shop: None,
    };

    // Build JSON preserving raw editor-supplied `battle`/`shop` blobs verbatim
    // so template-specific keys are never dropped.
    let mut config = serde_json::to_value(&manifest).expect("manifest serializes");
    if let Some(obj) = config.as_object_mut() {
        if let Some(battle) = &opts.battle {
            obj.insert("battle".to_string(), battle.clone());
        }
        if let Some(shop) = &opts.shop {
            obj.insert("shop".to_string(), shop.clone());
        }
    }

    let data_prefix = data_root.trim_start_matches("./").trim_end_matches('/');
    let gfx_prefix = gfx_root.trim_start_matches("./").trim_end_matches('/');
    let mut dirs = vec![
        format!("{data_prefix}/maps"),
        format!("{data_prefix}/tiles"),
        format!("{data_prefix}/stories/characters"),
        format!("{data_prefix}/stories/quests"),
        format!("{data_prefix}/stories/arcs"),
        gfx_prefix.to_string(),
        "assets/scenes".to_string(),
    ];
    if let Some(tables) = opts.tables.as_array() {
        for t in tables {
            if let Some(dir) = t
                .get("dir")
                .and_then(Value::as_str)
                .filter(|d| !d.is_empty())
            {
                dirs.push(format!("{data_prefix}/{dir}"));
            }
        }
    }

    let creator = opts.creator.as_deref().unwrap_or("`dotzuki new`");
    let main_scene = opts
        .main_scene
        .clone()
        .unwrap_or_else(|| DEFAULT_MAIN_SCENE.to_string());
    let files = vec![
        SkeletonFile {
            path: ".dotzuki-editor.json".to_string(),
            content: serde_json::to_string_pretty(&config).expect("config pretty-prints"),
        },
        SkeletonFile {
            path: "assets/scenes/main.scene".to_string(),
            content: main_scene,
        },
        SkeletonFile {
            path: "README.md".to_string(),
            content: skeleton_readme(&opts.name, creator),
        },
    ];

    ProjectSkeleton {
        manifest,
        config,
        dirs,
        files,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_skeleton_has_twelve_activities_and_core_files() {
        let sk = build_project_skeleton(&SkeletonOptions {
            name: "Demo".into(),
            include_game_section: true,
            ..Default::default()
        });
        assert_eq!(sk.manifest.activities.len(), 12);
        assert_eq!(sk.config["name"], "Demo");
        assert!(sk.files.iter().any(|f| f.path == ".dotzuki-editor.json"));
        assert!(sk
            .files
            .iter()
            .any(|f| f.path == "assets/scenes/main.scene"));
        assert!(sk.files.iter().any(|f| f.path == "README.md"));
        assert!(sk.dirs.iter().any(|d| d == "data/maps"));
        assert!(sk.dirs.iter().any(|d| d == "data/stories/characters"));
    }
}
