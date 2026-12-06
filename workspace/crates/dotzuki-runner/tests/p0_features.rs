//! Integration tests for P0 Zero-Rust runner capabilities:
//! - P0.1: cutscene commands (give/take items & money, object visibility toggle,
//!         scripted movement, facing, overhead emotion bubbles);
//! - P0.2: dynamic party roster (`joinParty` / `leaveParty` / `inParty`) and
//!         full bag item effects (revive, MP restore, status cure);
//! - P0.3: persistent typed `vars` (`setVar`/`addVar`/`getVar`/`delVar`) and
//!         3-slot save/load management with metadata preview.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use dotzuki_engine::overworld::types::Direction;
use dotzuki_renderer::input::{GbButton, InputState};
use dotzuki_runner::save::SaveVar;
use dotzuki_runner::{LoadedProject, RunnerGame, RunnerOptions, DEFAULT_SAVE_FILE};

static NEXT_ID: AtomicU32 = AtomicU32::new(0);

struct TestDir(PathBuf);

impl TestDir {
    fn new(test: &str) -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "dotzuki-runner-p0-{test}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        TestDir(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn copy_dir(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for entry in fs::read_dir(src).unwrap() {
        let entry = entry.unwrap();
        let to = dst.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &to);
        } else {
            fs::copy(entry.path(), &to).unwrap();
        }
    }
}

fn write_tileset(map_dir: &Path) {
    let tile = 16u32;
    let mut img = image::RgbaImage::new(tile * 4, tile);
    for i in 0..4 {
        for y in 0..tile {
            for x in 0..tile {
                img.put_pixel(i * tile + x, y, image::Rgba([0xFF, 0xFF, 0xFF, 0xFF]));
            }
        }
    }
    img.save(map_dir.join("tileset.png")).unwrap();
}

fn demo_project(test: &str) -> (TestDir, PathBuf) {
    let tmp = TestDir::new(test);
    let root = tmp.path().join("demo");
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/demo");
    copy_dir(&fixture, &root);
    write_tileset(&root.join("data/maps/Town"));
    write_tileset(&root.join("data/maps/Cave"));
    (tmp, root)
}

fn frame(game: &mut RunnerGame, mask: u16) {
    let mut input = InputState::new();
    input.set_from_bitmask(mask);
    game.update(&input);
}

fn press(game: &mut RunnerGame, btn: GbButton) {
    frame(game, btn.bit_mask());
    frame(game, 0);
}

fn step_frames(game: &mut RunnerGame, n: u32) {
    for _ in 0..n {
        frame(game, 0);
    }
}

fn dismiss_dialogue(game: &mut RunnerGame) {
    for _ in 0..20 {
        if game.dialogue_text().is_none() {
            return;
        }
        press(game, GbButton::A);
    }
}

#[test]
fn scene_commands_items_vars_party_cutscene_and_object_visibility() {
    let (_tmp, root) = demo_project("scene_cmds");

    // Seed bryn hero + items table and manifest battle config with `starting: ["aria"]`.
    fs::write(
        root.join("data/heroes/bryn.json"),
        r#"{"id":"bryn","name":"Bryn","hp":80,"atk":12,"def":14,"spd":10,"mp":30,"skills":[]}"#,
    )
    .unwrap();
    fs::create_dir_all(root.join("data/items")).unwrap();
    fs::write(
        root.join("data/items/herb.json"),
        r#"{"id":"herb","name":"Herb","heal":25}"#,
    )
    .unwrap();

    // Update manifest to wire heroes (starting with Aria only) + items table.
    let manifest_path = root.join(".dotzuki-editor.json");
    let mut manifest: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&manifest_path).unwrap()).unwrap();
    manifest["activities"][2]["config"]["tables"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "id": "items",
            "label": "Items",
            "dir": "items",
            "icon": "",
            "idField": "id",
            "fields": [
                {"id": "name", "label": "Name", "type": "string"},
                {"id": "heal", "label": "Heal", "type": "number"}
            ]
        }));
    manifest["battle"]["party"]["starting"] = serde_json::json!(["aria"]);
    manifest["battle"]["items"] = serde_json::json!({
        "table": "items",
        "starting": {}
    });
    fs::write(
        &manifest_path,
        serde_json::to_string_pretty(&manifest).unwrap(),
    )
    .unwrap();

    // Author a Town scene exercising P0.1 + P0.2 + P0.3 commands.
    let scene_src = r#"
game_scene Town {
    @storylines {
        giveItem("herb", 2)
        giveMoney(50)
        setVar("heroName", "Kai")
        addVar("questStep", 2)
        addVar("questStep", 1)
        @if (hasItem("herb", 2)) {
            takeItem("herb", 1)
        }
        joinParty("bryn", 5)
        showEmotionBubble("player", "!")
        hideObjectByName("Guide")
        @speaker("Guide") {
            "Done!"
        }
    }
}
"#;
    fs::write(root.join("data/maps/Town/script.scene"), scene_src).unwrap();

    let save_file = root.join(DEFAULT_SAVE_FILE);
    let project = LoadedProject::load(&root).expect("load project");
    let mut game = RunnerGame::new(
        project,
        RunnerOptions {
            save_file: Some(save_file.clone()),
            write_saves: true,
            ..RunnerOptions::default()
        },
    )
    .expect("boot");

    // Advance past the 24-frame emotion bubble to reach the final dialogue.
    step_frames(&mut game, 30);
    assert_eq!(game.dialogue_text().as_deref(), Some("Guide: Done!"));
    dismiss_dialogue(&mut game);

    assert_eq!(game.money(), 150, "start 100 + giveMoney(50)");
    assert_eq!(
        game.var("heroName"),
        Some(&SaveVar::Text("Kai".to_string()))
    );
    assert_eq!(game.var("questStep"), Some(&SaveVar::Number(3.0)));

    // Open Party menu: both Aria and newly recruited Bryn should be listed.
    press(&mut game, GbButton::Start);
    press(&mut game, GbButton::A);
    let party_lines = game.menu_lines().expect("party view");
    assert!(
        party_lines.iter().any(|l| l.contains("Aria")),
        "{party_lines:?}"
    );
    assert!(
        party_lines.iter().any(|l| l.contains("Bryn")),
        "{party_lines:?}"
    );
    press(&mut game, GbButton::B);
    press(&mut game, GbButton::B);

    // Guide at (2, 1) was hidden by `hideObjectByName("Guide")`, so facing it
    // and pressing A should not open dialogue.
    game.debug_place(1, 1, Direction::Right);
    press(&mut game, GbButton::A);
    assert!(
        game.dialogue_text().is_none(),
        "hidden Guide is not talkable"
    );

    // Reload from save: vars, party roster, money, and hidden object persist.
    let project = LoadedProject::load(&root).expect("reload project");
    let mut reloaded = RunnerGame::new(
        project,
        RunnerOptions {
            save_file: Some(save_file),
            ..RunnerOptions::default()
        },
    )
    .expect("resume");
    assert_eq!(reloaded.money(), 150);
    assert_eq!(
        reloaded.var("heroName"),
        Some(&SaveVar::Text("Kai".to_string()))
    );
    assert_eq!(reloaded.var("questStep"), Some(&SaveVar::Number(3.0)));
    reloaded.debug_place(1, 1, Direction::Right);
    press(&mut reloaded, GbButton::A);
    assert!(
        reloaded.dialogue_text().is_none(),
        "hidden Guide persists across save/load"
    );
}

#[test]
fn bag_items_support_revive_mp_restore_and_status_cure() {
    let (_tmp, root) = demo_project("bag_effects");

    fs::write(
        root.join("data/heroes/bryn.json"),
        r#"{"id":"bryn","name":"Bryn","hp":80,"atk":12,"def":14,"spd":10,"mp":30,"skills":[]}"#,
    )
    .unwrap();
    fs::create_dir_all(root.join("data/items")).unwrap();
    fs::write(
        root.join("data/items/antidote.json"),
        r#"{"id":"antidote","name":"Antidote","cureStatus":"poison"}"#,
    )
    .unwrap();
    fs::write(
        root.join("data/items/ether.json"),
        r#"{"id":"ether","name":"Ether","healMp":15}"#,
    )
    .unwrap();
    fs::write(
        root.join("data/items/phoenix.json"),
        r#"{"id":"phoenix","name":"Phoenix","revive":true,"reviveHp":40}"#,
    )
    .unwrap();

    let manifest_path = root.join(".dotzuki-editor.json");
    let mut manifest: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&manifest_path).unwrap()).unwrap();
    manifest["activities"][2]["config"]["tables"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "id": "items",
            "label": "Items",
            "dir": "items",
            "icon": "",
            "idField": "id",
            "fields": [
                {"id": "name", "label": "Name", "type": "string"},
                {"id": "heal", "label": "Heal", "type": "number"},
                {"id": "healMp", "label": "Heal MP", "type": "number"},
                {"id": "revive", "label": "Revive", "type": "boolean"},
                {"id": "reviveHp", "label": "Revive HP", "type": "number"},
                {"id": "cureStatus", "label": "Cure Status", "type": "string"}
            ]
        }));
    manifest["battle"]["items"] = serde_json::json!({
        "table": "items",
        "starting": {"antidote": 1, "ether": 1, "phoenix": 1}
    });
    fs::write(
        &manifest_path,
        serde_json::to_string_pretty(&manifest).unwrap(),
    )
    .unwrap();

    // Seed a save where Aria is poisoned with low MP, and Bryn is fainted.
    let save_file = root.join(DEFAULT_SAVE_FILE);
    fs::write(
        &save_file,
        r#"{
            "version": 3,
            "map": "Town",
            "player": {"x": 1, "y": 1, "facing": "down"},
            "flags": {"__played_main_Town": true},
            "party": [
                {"id": "aria", "hp": 60, "mp": 5, "status": "poison"},
                {"id": "bryn", "hp": 0, "mp": 10}
            ],
            "inventory": {"antidote": 1, "ether": 1, "phoenix": 1}
        }"#,
    )
    .unwrap();

    let project = LoadedProject::load(&root).expect("load project");
    let mut game = RunnerGame::new(
        project,
        RunnerOptions {
            save_file: Some(save_file),
            ..RunnerOptions::default()
        },
    )
    .expect("boot from save");

    // Open Bag → entries sorted: Antidote, Ether, Phoenix.
    press(&mut game, GbButton::Start);
    press(&mut game, GbButton::Down);
    press(&mut game, GbButton::A);
    assert_eq!(
        game.menu_lines().unwrap(),
        vec!["Antidote ×1", "Ether ×1", "Phoenix ×1"]
    );

    // 1. Antidote on Aria (row 0) cures poison.
    press(&mut game, GbButton::A);
    press(&mut game, GbButton::A);
    let note = game.menu_lines().unwrap();
    assert!(note[0].contains("Aria"), "{note:?}");
    press(&mut game, GbButton::A); // dismiss note → back to Bag

    // 2. Ether (now row 0) on Aria restores 15 MP (5 → 20).
    press(&mut game, GbButton::A);
    press(&mut game, GbButton::A);
    let note = game.menu_lines().unwrap();
    assert!(note[0].contains("15 MP"), "{note:?}");
    press(&mut game, GbButton::A);

    // 3. Phoenix (now row 0) on Bryn (row 1) revives Bryn with 40 HP.
    press(&mut game, GbButton::A);
    press(&mut game, GbButton::Down);
    press(&mut game, GbButton::A);
    let note = game.menu_lines().unwrap();
    assert!(note[0].contains("Bryn"), "{note:?}");
    press(&mut game, GbButton::A);

    // Bag is now empty; check Party view to verify all three effects.
    press(&mut game, GbButton::B); // Bag → Root
    press(&mut game, GbButton::A); // Party
    let party = game.menu_lines().unwrap();
    assert!(
        party.iter().any(|l| l == "Aria HP 60/60 MP 20/20"),
        "Aria cured and MP restored: {party:?}"
    );
    assert!(
        party.iter().any(|l| l == "Bryn HP 40/80 MP 10/30"),
        "Bryn revived at 40 HP: {party:?}"
    );
}

#[test]
fn multi_slot_save_and_load_round_trip() {
    let (_tmp, root) = demo_project("multislot");
    let save_file = root.join(DEFAULT_SAVE_FILE);
    let project = LoadedProject::load(&root).expect("load project");
    let mut game = RunnerGame::new(
        project,
        RunnerOptions {
            save_file: Some(save_file),
            ..RunnerOptions::default()
        },
    )
    .expect("boot");
    dismiss_dialogue(&mut game);

    // Save slot 1 with var="slot1".
    game.set_var("branch", SaveVar::Text("slot1".to_string()));
    step_frames(&mut game, 120); // 2 seconds play time
    game.save_to_slot(0);

    // Mutate state and save slot 2 via the Start menu.
    game.set_var("branch", SaveVar::Text("slot2".to_string()));
    press(&mut game, GbButton::Start);
    press(&mut game, GbButton::Down);
    press(&mut game, GbButton::Down); // Save
    press(&mut game, GbButton::A); // opens 3-slot picker
    let slot_lines = game.menu_lines().expect("slot picker");
    assert_eq!(slot_lines.len(), 3);
    assert!(
        slot_lines[0].contains("Town"),
        "slot 1 preview: {slot_lines:?}"
    );
    assert!(
        slot_lines[1].contains("(empty)"),
        "slot 2 empty: {slot_lines:?}"
    );

    press(&mut game, GbButton::Down); // move to Slot 2
    press(&mut game, GbButton::A); // save to Slot 2
    assert_eq!(game.menu_lines().unwrap(), vec!["Game saved."]);
    press(&mut game, GbButton::A); // dismiss note → Root

    // Re-open SaveSlots, press Right to switch to Load mode, and load Slot 1.
    press(&mut game, GbButton::Down);
    press(&mut game, GbButton::Down);
    press(&mut game, GbButton::A); // opens SaveSlots (cursor at active slot 2)
    press(&mut game, GbButton::Right); // toggle to Load mode
    press(&mut game, GbButton::Up); // move to Slot 1
    press(&mut game, GbButton::A); // load Slot 1

    assert!(game.menu_lines().is_none(), "loading closed the menu");
    assert_eq!(
        game.var("branch"),
        Some(&SaveVar::Text("slot1".to_string())),
        "loaded Slot 1 state"
    );

    // Load Slot 2 programmatically and verify its state too.
    assert!(game.load_from_slot(1));
    assert_eq!(
        game.var("branch"),
        Some(&SaveVar::Text("slot2".to_string()))
    );
    assert!(!game.load_from_slot(2), "Slot 3 is still empty");
}

#[test]
fn equipment_equip_unequip_stat_bonuses_and_save_persistence() {
    let (_tmp, root) = demo_project("equip");
    fs::create_dir_all(root.join("data/items")).unwrap();
    fs::write(
        root.join("data/items/iron_sword.json"),
        r#"{"id":"iron_sword","name":"Iron Sword","equipSlot":"weapon","atkBonus":8}"#,
    )
    .unwrap();
    fs::write(
        root.join("data/items/steel_sword.json"),
        r#"{"id":"steel_sword","name":"Steel Sword","equipSlot":"weapon","atkBonus":15}"#,
    )
    .unwrap();

    let manifest_path = root.join(".dotzuki-editor.json");
    let mut manifest: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&manifest_path).unwrap()).unwrap();
    manifest["activities"][2]["config"]["tables"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "id": "items",
            "label": "Items",
            "dir": "items",
            "icon": "",
            "idField": "id",
            "fields": [
                {"id": "name", "label": "Name", "type": "string"},
                {"id": "equipSlot", "label": "Slot", "type": "string"},
                {"id": "atkBonus", "label": "ATK Bonus", "type": "number"}
            ]
        }));
    manifest["battle"]["items"] = serde_json::json!({
        "table": "items",
        "starting": {"iron_sword": 1, "steel_sword": 1}
    });
    fs::write(
        &manifest_path,
        serde_json::to_string_pretty(&manifest).unwrap(),
    )
    .unwrap();

    let save_file = root.join(DEFAULT_SAVE_FILE);
    let project = LoadedProject::load(&root).expect("load project");
    let mut game = RunnerGame::new(
        project,
        RunnerOptions {
            save_file: Some(save_file.clone()),
            ..RunnerOptions::default()
        },
    )
    .expect("boot");
    dismiss_dialogue(&mut game);

    // Open Bag → Iron Sword (row 0), Steel Sword (row 1).
    press(&mut game, GbButton::Start);
    press(&mut game, GbButton::Down);
    press(&mut game, GbButton::A);
    assert_eq!(
        game.menu_lines().unwrap(),
        vec!["Iron Sword ×1", "Steel Sword ×1"]
    );

    // Select Iron Sword → target list previews `Aria ATK+8`.
    press(&mut game, GbButton::A);
    assert_eq!(game.menu_lines().unwrap(), vec!["Aria ATK+8"]);
    press(&mut game, GbButton::A); // equip Iron Sword on Aria
    assert_eq!(
        game.menu_lines().unwrap(),
        vec!["Aria equipped Iron Sword!"]
    );
    press(&mut game, GbButton::A); // dismiss note → Bag now has Steel Sword only
    assert_eq!(game.menu_lines().unwrap(), vec!["Steel Sword ×1"]);

    // Equip Steel Sword on Aria → swaps Iron Sword back to the Bag!
    press(&mut game, GbButton::A);
    press(&mut game, GbButton::A);
    assert_eq!(
        game.menu_lines().unwrap(),
        vec!["Aria equipped Steel Sword!"]
    );
    press(&mut game, GbButton::A);
    assert_eq!(game.menu_lines().unwrap(), vec!["Iron Sword ×1"]);

    // Back to Root → Party view shows boosted ATK (12 + 15 = 27) and EQ: Steel Sword.
    press(&mut game, GbButton::B);
    press(&mut game, GbButton::A);
    let party = game.menu_lines().unwrap();
    assert!(
        party.iter().any(|l| l.contains("ATK 27")),
        "boosted ATK: {party:?}"
    );
    assert!(
        party.iter().any(|l| l == "EQ: Steel Sword"),
        "equipped item listed: {party:?}"
    );

    // Save to slot 0, reload, and verify equipment persists.
    game.save_to_slot(0);
    let project = LoadedProject::load(&root).expect("reload");
    let mut reloaded = RunnerGame::new(
        project,
        RunnerOptions {
            save_file: Some(save_file),
            ..RunnerOptions::default()
        },
    )
    .expect("resume");
    press(&mut reloaded, GbButton::Start);
    press(&mut reloaded, GbButton::A); // Party
    let party = reloaded.menu_lines().unwrap();
    assert!(
        party.iter().any(|l| l.contains("ATK 27")),
        "persisted boosted ATK: {party:?}"
    );

    // Press Right in Party → opens Equip screen; A on weapon slot unequips Steel Sword!
    press(&mut reloaded, GbButton::Right);
    let eq_lines = reloaded.menu_lines().unwrap();
    assert_eq!(eq_lines[0], "weapon: Steel Sword");
    press(&mut reloaded, GbButton::A);
    assert_eq!(
        reloaded.menu_lines().unwrap(),
        vec!["Aria unequipped Steel Sword."]
    );
}

#[test]
fn custom_gui_screen_mounts_updates_renders_and_hides() {
    let (_tmp, root) = demo_project("gui_mount");
    // Place a .gui screen in assets/scenes (the project's scenesDir).
    fs::write(
        root.join("assets/scenes/quest_hud.gui"),
        "screen QuestHud {\n  panel {\n    rect = {tx: 0, ty: 0, tw: 20, th: 3}\n    text(\"{questTitle}\") { rect = {tx: 1, ty: 1, tw: 18, th: 1} }\n  }\n}\n",
    )
    .unwrap();

    fs::write(
        root.join("data/maps/Town/script.scene"),
        r#"
game_scene Town {
    @storylines {
        showScene("QuestHud")
        updateUI("QuestHud", "{\"questTitle\": \"Find the Relic\"}")
        @speaker("Guide") {
            "HUD active!"
        }
        hideScene("QuestHud")
    }
}
"#,
    )
    .unwrap();

    let project = LoadedProject::load(&root).expect("load project");
    assert!(
        project.ui_layout_json("QuestHud").is_some(),
        "QuestHud.gui compiled into project report"
    );
    let mut game = RunnerGame::new(project, RunnerOptions::default()).expect("boot");
    assert_eq!(game.mounted_ui_names(), vec!["QuestHud"]);
    assert_eq!(game.dialogue_text().as_deref(), Some("Guide: HUD active!"));

    // Drawing with a mounted .gui overlay succeeds without error.
    let mut fb = dotzuki_renderer::FrameBuffer::new(
        dotzuki_renderer::RenderConfig::new(160, 144),
        dotzuki_engine::render::Rgba::BLACK,
    );
    game.draw(&mut fb);

    // Dismissing dialogue runs hideScene("QuestHud").
    dismiss_dialogue(&mut game);
    assert!(game.mounted_ui_names().is_empty(), "QuestHud unmounted");
}

#[test]
fn scene_import_interpolation_and_dynamic_native_ast_args() {
    let (_tmp, root) = demo_project("scene_p1");
    // Shared scene with reusable variable + storyline.
    fs::write(
        root.join("data/maps/Town/common.scene"),
        r#"
game_scene Common {
    @variables {
        greeting = "Welcome"
        waitFrames = 2
    }
    @storyline("shared_inn") {
        @speaker("Innkeeper") {
            "{greeting}, traveler!"
        }
    }
}
"#,
    )
    .unwrap();

    fs::write(
        root.join("data/maps/Town/script.scene"),
        r#"
@import "common.scene"

game_scene Town {
    @storylines {
        hero = "Aria"
        delay(waitFrames)
        @speaker("Guide") {
            "{greeting}, {hero}!"
        }
    }
}
"#,
    )
    .unwrap();

    let project = LoadedProject::load(&root).expect("load project with @import");
    let mut game = RunnerGame::new(project, RunnerOptions::default()).expect("boot");
    // `delay(waitFrames)` suspends 2 frames on the native AST interpreter.
    assert!(game.dialogue_text().is_none(), "delaying 2 frames");
    step_frames(&mut game, 3);
    assert_eq!(
        game.dialogue_text().as_deref(),
        Some("Guide: Welcome, Aria!"),
        "interpolated both imported var and local var"
    );
}

#[test]
fn declarative_link_play_scene_commands_open_and_close_room() {
    let (_tmp, root) = demo_project("link_scene");
    fs::write(
        root.join("data/maps/Town/script.scene"),
        r#"
game_scene Town {
    @storylines {
        openLinkRoom("colosseum-1")
        @if (isLinkConnected()) {
            @speaker("Attendant") {
                "Link room ready!"
            }
        }
        closeLinkRoom()
    }
}
"#,
    )
    .unwrap();

    let project = LoadedProject::load(&root).expect("load project");
    let mut game = RunnerGame::new(project, RunnerOptions::default()).expect("boot");
    assert_eq!(game.link_room(), Some("colosseum-1"));
    assert_eq!(
        game.dialogue_text().as_deref(),
        Some("Attendant: Link room ready!")
    );
    dismiss_dialogue(&mut game);
    assert_eq!(game.link_room(), None);
}
