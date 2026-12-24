//! Integration tests for the overworld Start menu (party / bag / save), the
//! `openShop` shop flow, the game-over whiteout, and save v3 (money) — all
//! against the committed fixture project (`tests/fixtures/demo/`).
//!
//! All tests drive the game windowless through the public
//! [`RunnerGame::update`]/[`RunnerGame::draw`] API with synthetic input — no
//! winit, no pixels. Tilesets are generated in code (mirrors `battle.rs`).

#[path = "support/frames.rs"]
mod frames;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use dotzuki_engine::overworld::types::Direction;
use dotzuki_renderer::input::{GbButton, InputState};
use dotzuki_runner::{LoadedProject, RunnerGame, RunnerOptions};

static NEXT_ID: AtomicU32 = AtomicU32::new(0);

/// Unique temp directory, removed on drop.
struct TestDir(PathBuf);

impl TestDir {
    fn new(test: &str) -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "dotzuki-runner-menus-{test}-{}-{id}",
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

/// Write a 64×16 `tileset.png` (four 16×16 flat-colour tiles, row-major).
fn write_tileset(map_dir: &Path) {
    let tile = 16u32;
    let mut img = image::RgbaImage::new(tile * 4, tile);
    for (i, &[r, g, b, a]) in [
        [0xFF, 0x00, 0x00, 0xFF],
        [0x00, 0xFF, 0x00, 0xFF],
        [0x00, 0x00, 0xFF, 0xFF],
        [0xFF, 0xFF, 0x00, 0xFF],
    ]
    .iter()
    .enumerate()
    {
        for y in 0..tile {
            for x in 0..tile {
                img.put_pixel(i as u32 * tile + x, y, image::Rgba([r, g, b, a]));
            }
        }
    }
    img.save(map_dir.join("tileset.png")).unwrap();
}

/// Copy the committed fixture into a temp dir and generate its tilesets.
fn demo_project(test: &str) -> (TestDir, PathBuf) {
    let tmp = TestDir::new(test);
    let root = tmp.path().join("demo");
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/demo");
    copy_dir(&fixture, &root);
    write_tileset(&root.join("data/maps/Town"));
    write_tileset(&root.join("data/maps/Cave"));
    (tmp, root)
}

fn boot(test: &str) -> (TestDir, RunnerGame) {
    let (tmp, root) = demo_project(test);
    let project = LoadedProject::load(&root).expect("load demo project");
    let opts = RunnerOptions {
        rng_script: Some(vec![50, 100, 1]),
        ..RunnerOptions::default()
    };
    let game = RunnerGame::new(project, opts).expect("boot game");
    (tmp, game)
}

/// Update the game one frame with `mask` held (fresh InputState ⇒ just-press).
fn frame(game: &mut RunnerGame, mask: u16) {
    let mut input = InputState::new();
    input.set_from_bitmask(mask);
    game.update(&input);
}

fn idle(game: &mut RunnerGame, n: u32) {
    for _ in 0..n {
        frame(game, 0);
    }
}

fn press(game: &mut RunnerGame, button: GbButton) {
    frame(game, button.bit_mask());
    idle(game, 1);
}

fn press_a(game: &mut RunnerGame) {
    press(game, GbButton::A);
}

/// Press A until no textbox/choice/whiteout is on screen (bounded).
fn dismiss_dialogue(game: &mut RunnerGame) {
    for _ in 0..40 {
        if game.dialogue_text().is_none() && game.choice_options().is_none() {
            return;
        }
        press_a(game);
    }
    panic!("dialogue did not close after 40 A presses");
}

/// Add an items table (schema + Potion/Elixir/Tent records) and the manifest
/// `battle.items` block to a copied fixture project. The Potion heals and is
/// cheap, the Elixir heals and is unaffordable on the default 100 G… barely,
/// the Tent does nothing (healHp 0 ⇒ unusable).
fn write_items(root: &Path) {
    let path = root.join(".dotzuki-editor.json");
    let mut manifest: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    {
        let activities = manifest["activities"].as_array_mut().unwrap();
        let data = activities
            .iter_mut()
            .find(|a| a["id"] == "data")
            .expect("data activity");
        data["config"]["tables"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({
                "id": "items", "label": "Items", "dir": "items", "icon": "", "idField": "id",
                "fields": [ {"id": "name"}, {"id": "healHp"}, {"id": "price"}, {"id": "effect"} ]
            }));
    }
    manifest["battle"]["items"] =
        serde_json::json!({ "table": "items", "healField": "healHp", "starting": { "potion": 3 } });
    fs::write(&path, serde_json::to_string_pretty(&manifest).unwrap()).unwrap();
    fs::create_dir_all(root.join("data/items")).unwrap();
    fs::write(
        root.join("data/items/potion.json"),
        r#"{ "id": "potion", "name": "Potion", "healHp": 50, "price": 20, "effect": "Restores 50 HP" }"#,
    )
    .unwrap();
    fs::write(
        root.join("data/items/elixir.json"),
        r#"{ "id": "elixir", "name": "Elixir", "healHp": 999, "price": 200, "effect": "Restores all HP" }"#,
    )
    .unwrap();
    fs::write(
        root.join("data/items/tent.json"),
        r#"{ "id": "tent", "name": "Tent", "healHp": 0, "price": 50, "effect": "Rest at camp" }"#,
    )
    .unwrap();
}

/// Patch the Town scene with a `shop_test` storyline routed to the Guide:
/// open a shop, then a follow-up line.
fn write_shop_scene(root: &Path) {
    fs::write(
        root.join("data/maps/Town/script.scene"),
        r#"game_scene Town {
    @storylines {
        @speaker("Guide") {
            "Welcome to Town."
        }
    }
    @storyline("shop_test") {
        @trigger(map = "Town", npc = "Guide")
        @command("openShop", ["potion", "elixir"])
        @speaker("Guide") {
            "Come again!"
        }
    }
}
"#,
    )
    .unwrap();
}

/// Walk from boot to facing the Cave's Boss NPC (Town main → warp →
/// cave_enter → stand below the Boss at (1,1)).
fn reach_boss(game: &mut RunnerGame) {
    dismiss_dialogue(game); // Town main
    for _ in 0..8 {
        frame(game, GbButton::Left.bit_mask());
    }
    idle(game, 2 * 10 + 2); // warp fade out + in
    assert_eq!(game.current_map_id(), Some("Cave"));
    dismiss_dialogue(game); // cave_enter
    game.debug_place(1, 2, Direction::Up);
}

/// Play the armed battle with auto-A (Fight → first skill every round) and
/// collect the narration. Does NOT dismiss any post-battle text.
fn auto_battle(game: &mut RunnerGame) -> Vec<String> {
    let mut narration: Vec<String> = Vec::new();
    for _ in 0..120 {
        let Some(battle) = game.battle() else { break };
        if let Some(line) = battle.current_line() {
            narration.push(line.to_string());
        }
        press_a(game);
    }
    narration
}

// ── Start menu ────────────────────────────────────────────────────────────────

#[test]
fn start_menu_opens_and_closes() {
    let (_tmp, mut game) = boot("openclose");
    dismiss_dialogue(&mut game); // Town main
    assert!(game.menu_lines().is_none(), "no menu in the overworld");

    press(&mut game, GbButton::Start);
    assert_eq!(
        game.menu_lines().expect("menu open"),
        vec!["Party", "Bag", "Save", "Close"]
    );

    // B closes; Start reopens; the Close entry closes too.
    press(&mut game, GbButton::B);
    assert!(game.menu_lines().is_none(), "B closed the menu");
    press(&mut game, GbButton::Start);
    assert!(game.menu_lines().is_some(), "Start reopens the menu");
    for _ in 0..3 {
        press(&mut game, GbButton::Down);
    }
    press_a(&mut game); // Close
    assert!(game.menu_lines().is_none(), "Close entry closed the menu");

    // The overworld is live again: talking to the Guide works. (The spawn
    // tile is hemmed in by walls/the warp/the Guide, so dialogue — not
    // walking — is the unfreeze probe here.)
    game.debug_place(1, 1, Direction::Right);
    press_a(&mut game);
    assert!(
        game.dialogue_text().is_some(),
        "menu close unfreezes the overworld"
    );
}

#[test]
fn party_view_shows_record_details() {
    let (_tmp, mut game) = boot("partyview");
    dismiss_dialogue(&mut game);
    press(&mut game, GbButton::Start);
    press_a(&mut game); // Party

    let lines = game.menu_lines().expect("party view open");
    // Base stats from the record, current HP/MP full (no battle yet).
    assert!(
        lines.contains(&"Aria HP 60/60 MP 20/20".to_string()),
        "{lines:?}"
    );
    assert!(
        lines.contains(&"ATK 12 DEF 10 SPD 15 grass".to_string()),
        "{lines:?}"
    );
    assert!(
        lines.contains(&"Skills: Slash, Fire Bolt, Heal, Focus".to_string()),
        "{lines:?}"
    );

    // B backs out to the root menu.
    press(&mut game, GbButton::B);
    assert_eq!(
        game.menu_lines().expect("back at root"),
        vec!["Party", "Bag", "Save", "Close"]
    );
}

/// Boot the fixture with a hand-written v3 save: Aria at 32/60, Bryn fainted,
/// 2 potions + 1 tent, 100 G. Returns the game in the overworld (resume
/// skips the opening dispatch, so no textbox is up).
fn boot_from_hurt_save(test: &str) -> (TestDir, RunnerGame) {
    let (tmp, root) = demo_project(test);
    write_items(&root);
    fs::write(
        root.join("data/heroes/bryn.json"),
        r#"{
  "id": "bryn",
  "name": "Bryn",
  "hp": 80,
  "atk": 14,
  "def": 12,
  "spd": 10,
  "mp": 60,
  "element": "fire",
  "skills": ["fire-bolt", "slash"]
}"#,
    )
    .unwrap();
    let save_file = root.join("test-save.json");
    fs::write(
        &save_file,
        r#"{
  "version": 3,
  "map": "Town",
  "player": { "x": 1, "y": 1, "facing": "down" },
  "flags": { "__played_main_Town": true },
  "party": [
    { "id": "aria", "hp": 32, "mp": 20 },
    { "id": "bryn", "hp": 0, "mp": 60 }
  ],
  "inventory": { "potion": 2, "tent": 1 },
  "money": 100
}"#,
    )
    .unwrap();
    let project = LoadedProject::load(&root).expect("load demo project");
    let opts = RunnerOptions {
        save_file: Some(save_file),
        rng_script: Some(vec![50, 100, 1]),
        ..RunnerOptions::default()
    };
    let game = RunnerGame::new(project, opts).expect("boot from save");
    assert_eq!(game.player_tile(), (1, 1), "resumed at the saved tile");
    (tmp, game)
}

/// Open the Bag and move the cursor onto `row` (0-based bag entry).
fn open_bag_at(game: &mut RunnerGame, row: usize) {
    press(game, GbButton::Start);
    press(game, GbButton::Down); // Bag
    press_a(game);
    for _ in 0..row {
        press(game, GbButton::Down);
    }
}

#[test]
fn bag_heal_caps_at_max_and_decrements() {
    let (_tmp, mut game) = boot_from_hurt_save("bagheal");
    assert_eq!(game.money(), 100, "money from the save");

    // Bag rows come from the inventory (sorted by id), names from records.
    open_bag_at(&mut game, 0);
    assert_eq!(
        game.menu_lines().expect("bag open"),
        vec!["Potion ×2".to_string(), "Tent ×1".to_string()]
    );

    // Use the Potion → the member list marks Bryn (fainted) unselectable.
    press_a(&mut game);
    assert_eq!(
        game.menu_lines().expect("target pick"),
        vec!["Aria HP 32/60".to_string(), "× Bryn HP 0/80".to_string()]
    );

    // Heal Aria: 32 + 50 caps at 60 (28 healed), count 2 → 1.
    press_a(&mut game);
    assert_eq!(
        game.menu_lines().expect("heal note"),
        vec!["Aria recovered 28 HP!".to_string()]
    );
    press_a(&mut game); // dismiss the note → back to the Bag
    assert_eq!(
        game.menu_lines().expect("bag again"),
        vec!["Potion ×1".to_string(), "Tent ×1".to_string()]
    );

    // Close the menu: the heal and the count persist in the runner state.
    press(&mut game, GbButton::B); // Bag → root
    press(&mut game, GbButton::B); // root → closed
    assert!(game.menu_lines().is_none());
    let party = game.party_state().expect("party state");
    assert_eq!(party[0].hp, 60, "healed (capped at max)");
    assert_eq!(party[1].hp, 0, "Bryn untouched");
    assert_eq!(game.inventory().unwrap().get("potion"), Some(&1));
}

#[test]
fn bag_heal_does_not_revive_fainted_member() {
    let (_tmp, mut game) = boot_from_hurt_save("bagfaint");
    open_bag_at(&mut game, 0);
    press_a(&mut game); // Potion → target pick
    press(&mut game, GbButton::Down); // Bryn
    press_a(&mut game);
    assert_eq!(
        game.menu_lines().expect("rejection note"),
        vec!["It won't have any effect.".to_string()]
    );
    press_a(&mut game); // dismiss
    assert_eq!(
        game.inventory().unwrap().get("potion"),
        Some(&2),
        "the rejected heal kept the item"
    );
    assert_eq!(game.party_state().unwrap()[1].hp, 0, "still fainted");
}

#[test]
fn bag_unusable_item_shows_no_effect() {
    let (_tmp, mut game) = boot_from_hurt_save("bagtent");
    open_bag_at(&mut game, 1); // Tent (healHp 0)
    press_a(&mut game);
    assert_eq!(
        game.menu_lines().expect("no-effect note"),
        vec!["It won't have any effect.".to_string()]
    );
}

#[test]
fn save_from_menu_writes_a_resumable_file() {
    let (_tmp, root) = demo_project("menusave");
    let save_file = root.join("menu-save.json");
    let project = LoadedProject::load(&root).expect("load demo project");
    let opts = RunnerOptions {
        save_file: Some(save_file.clone()),
        // No write_saves: the menu Save must write anyway.
        ..RunnerOptions::default()
    };
    let mut game = RunnerGame::new(project, opts).expect("boot");
    dismiss_dialogue(&mut game);

    press(&mut game, GbButton::Start);
    press(&mut game, GbButton::Down);
    press(&mut game, GbButton::Down); // Save → opens 3-slot picker
    press_a(&mut game);
    assert_eq!(game.menu_lines().expect("slot picker").len(), 3);
    press_a(&mut game); // confirm Slot 1
    assert_eq!(
        game.menu_lines().expect("save confirmation"),
        vec!["Game saved.".to_string()]
    );

    let text = fs::read_to_string(&save_file).expect("menu save wrote the file");
    let raw: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(raw["version"], 3);
    assert_eq!(raw["map"], "Town");
    assert_eq!(raw["money"], 100, "default money persisted");

    // The file really resumes.
    let project = LoadedProject::load(&root).expect("load demo project");
    let opts = RunnerOptions {
        save_file: Some(save_file),
        ..RunnerOptions::default()
    };
    let game = RunnerGame::new(project, opts).expect("boot from the menu save");
    assert_eq!(game.current_map_id(), Some("Town"));
    assert!(game.flag("__played_main_Town"));
    assert_eq!(game.money(), 100);
}

#[test]
fn external_save_host_prevents_menu_disk_write() {
    let (_tmp, root) = demo_project("externalmenusave");
    let save_file = root.join("must-not-exist.json");
    let project = LoadedProject::load(&root).expect("load demo project");
    let mut game = RunnerGame::new(
        project,
        RunnerOptions {
            save_file: Some(save_file.clone()),
            external_saves: true,
            ..RunnerOptions::default()
        },
    )
    .expect("boot");
    dismiss_dialogue(&mut game);

    press(&mut game, GbButton::Start);
    press(&mut game, GbButton::Down);
    press(&mut game, GbButton::Down);
    press_a(&mut game); // Save -> player-managed note (no fake 3-slot disk picker!)
    assert_eq!(
        game.menu_lines().unwrap(),
        ["The player manages your save."]
    );

    assert!(!save_file.exists());
    assert!(game.export_save().is_some());

    press_a(&mut game); // dismiss note back to Root
    game.set_touch_ui(true);
    let mut frames = frames::Frames::new();
    tap(&mut game, &mut frames, 160., 136.);
    assert_eq!(
        game.menu_lines().unwrap(),
        ["The player manages your save."]
    );
    assert!(!game.tap(160., 136.));
    tap(&mut game, &mut frames, 160., 216.);
    assert_eq!(game.menu_lines().unwrap()[0], "Party");
    assert!(!save_file.exists());
}

// ── shops ─────────────────────────────────────────────────────────────────────

/// Boot with the shop scene + items, dismiss Town main, and talk to the
/// Guide (standing right of the spawn).
fn open_shop(test: &str) -> (TestDir, RunnerGame) {
    let (tmp, root) = demo_project(test);
    write_items(&root);
    write_shop_scene(&root);
    let project = LoadedProject::load(&root).expect("load demo project");
    let game = RunnerGame::new(project, RunnerOptions::default()).expect("boot");
    (tmp, game)
}

fn talk_to_guide(game: &mut RunnerGame) {
    dismiss_dialogue(game); // Town main
    game.debug_place(1, 1, Direction::Right); // face the Guide at (2,1)
    press_a(game); // talk → the shop_test storyline
}

#[test]
fn shop_buy_flow_and_exit_resumes_scene() {
    let (_tmp, mut game) = open_shop("shopbuy");
    talk_to_guide(&mut game);

    // The shop opens on its root: Buy / Sell / Exit.
    let rows = game.shop_lines().expect("shop open");
    assert_eq!(
        rows,
        vec!["Buy".to_string(), "Sell".to_string(), "Exit".to_string()],
        "{rows:?}"
    );
    assert_eq!(game.money(), 100);

    // Buy: the shelf on the default 100 G (no shop section in the fixture);
    // the unaffordable Elixir is marked.
    press_a(&mut game);
    let rows = game.shop_lines().expect("buy view");
    assert_eq!(
        rows,
        vec!["Potion 20 G".to_string(), "× Elixir 200 G".to_string()],
        "{rows:?}"
    );

    // Buy two Potions: 100 → 80 → 60, inventory 3 → 5 (starting counts).
    press_a(&mut game);
    assert_eq!(
        game.shop_lines().unwrap().last(),
        Some(&"Bought a Potion!".to_string())
    );
    press_a(&mut game); // dismiss the note
    press_a(&mut game); // buy again
    press_a(&mut game); // dismiss
    assert_eq!(game.money(), 60);
    assert_eq!(game.inventory().unwrap().get("potion"), Some(&5));

    // The Elixir stays unaffordable: A only shows the no-money note.
    press(&mut game, GbButton::Down);
    press_a(&mut game);
    assert_eq!(
        game.shop_lines().unwrap().last(),
        Some(&"Not enough money…".to_string())
    );
    assert_eq!(game.money(), 60, "blocked buys don't charge");
    assert_eq!(game.inventory().unwrap().get("elixir"), None);
    press_a(&mut game); // dismiss

    // B returns to the root; B again exits: the scene resumes with its
    // follow-up line.
    press(&mut game, GbButton::B);
    assert_eq!(
        game.shop_lines().expect("back at the root"),
        vec!["Buy".to_string(), "Sell".to_string(), "Exit".to_string()]
    );
    press(&mut game, GbButton::B);
    assert!(game.shop_lines().is_none(), "shop closed");
    let page = game.dialogue_text().expect("scene resumed");
    assert!(page.contains("Come again!"), "page: {page:?}");
    dismiss_dialogue(&mut game);
}

#[test]
fn shop_sell_flow_money_math_and_counts() {
    let (_tmp, mut game) = open_shop("shopsell");
    talk_to_guide(&mut game);

    // Root → Sell: the inventory (3 Potions from items.starting) at
    // floor(price / 2) = 10 G each.
    press(&mut game, GbButton::Down);
    press_a(&mut game);
    let rows = game.shop_lines().expect("sell view");
    assert_eq!(rows, vec!["Potion ×3 10 G".to_string()], "{rows:?}");

    // Sell two Potions: money 100 → 110 → 120, count 3 → 1.
    press_a(&mut game);
    assert_eq!(
        game.shop_lines().unwrap().last(),
        Some(&"Sold a Potion!".to_string())
    );
    press_a(&mut game); // dismiss
    assert_eq!(game.money(), 110);
    assert_eq!(game.inventory().unwrap().get("potion"), Some(&2));
    press_a(&mut game); // sell again
    press_a(&mut game); // dismiss
    assert_eq!(game.money(), 120);
    assert_eq!(game.inventory().unwrap().get("potion"), Some(&1));

    // Sell the last one: the stack leaves the inventory, the Sell list is
    // empty, and the Buy side never changed (still 3 potions' worth of
    // nothing bought — the shelf is unaffected).
    press_a(&mut game); // sell the last
    press_a(&mut game); // dismiss
    assert_eq!(game.money(), 130);
    assert_eq!(game.inventory().unwrap().get("potion"), None);
    assert_eq!(
        game.shop_lines().expect("empty sell view"),
        vec!["Nothing to sell.".to_string()]
    );

    // B → root → Exit entry: the scene resumes with its follow-up line.
    press(&mut game, GbButton::B);
    press(&mut game, GbButton::Down);
    press(&mut game, GbButton::Down);
    press_a(&mut game); // Exit
    let page = game.dialogue_text().expect("scene resumed");
    assert!(page.contains("Come again!"), "page: {page:?}");
    dismiss_dialogue(&mut game);
}

#[test]
fn shop_sell_zero_priced_item_sells_for_zero() {
    let (tmp, root) = demo_project("sellzero");
    write_items(&root);
    write_shop_scene(&root);
    // Hand the player a worthless item (price 0 ⇒ sells for 0, allowed).
    fs::write(
        root.join("data/items/pebble.json"),
        r#"{ "id": "pebble", "name": "Pebble", "healHp": 0, "price": 0, "effect": "Just a rock" }"#,
    )
    .unwrap();
    let path = root.join(".dotzuki-editor.json");
    let mut manifest: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    manifest["battle"]["items"]["starting"] = serde_json::json!({ "pebble": 1, "potion": 1 });
    fs::write(&path, serde_json::to_string_pretty(&manifest).unwrap()).unwrap();

    let project = LoadedProject::load(&root).expect("load demo project");
    let mut game = RunnerGame::new(project, RunnerOptions::default()).expect("boot");
    talk_to_guide(&mut game);

    // Root → Sell: Pebble 0 G (0/2), Potion 10 G (20/2) — sorted by id.
    press(&mut game, GbButton::Down);
    press_a(&mut game);
    let rows = game.shop_lines().expect("sell view");
    assert_eq!(
        rows,
        vec!["Pebble ×1 0 G".to_string(), "Potion ×1 10 G".to_string()],
        "{rows:?}"
    );

    // Selling the Pebble adds nothing but decrements the count.
    press_a(&mut game);
    assert_eq!(
        game.shop_lines().unwrap().last(),
        Some(&"Sold a Pebble!".to_string())
    );
    assert_eq!(game.money(), 100, "price 0 sells for 0");
    assert_eq!(game.inventory().unwrap().get("pebble"), None);
    let _ = tmp;
}

#[test]
fn shop_section_seeds_start_money() {
    let (tmp, root) = demo_project("shopsection");
    write_items(&root);
    write_shop_scene(&root);
    // An explicit shop section: 15 G start — the 20 G Potion is unaffordable.
    let path = root.join(".dotzuki-editor.json");
    let mut manifest: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    manifest["shop"] = serde_json::json!({ "currency": "G", "startMoney": 15 });
    fs::write(&path, serde_json::to_string_pretty(&manifest).unwrap()).unwrap();

    let project = LoadedProject::load(&root).expect("load demo project");
    let mut game = RunnerGame::new(project, RunnerOptions::default()).expect("boot");
    assert_eq!(game.money(), 15, "startMoney from the shop section");
    talk_to_guide(&mut game);
    press_a(&mut game); // root → Buy
    assert_eq!(
        game.shop_lines().expect("buy view"),
        vec!["× Potion 20 G".to_string(), "× Elixir 200 G".to_string()]
    );
    press_a(&mut game);
    assert_eq!(
        game.shop_lines().unwrap().last(),
        Some(&"Not enough money…".to_string())
    );
    assert_eq!(game.money(), 15);
    let _ = tmp;
}

// ── game-over whiteout ────────────────────────────────────────────────────────

#[test]
fn scene_heal_revives_saved_party_members_before_the_next_battle() {
    let (_tmp, root) = demo_project("scene-heal");
    let script = root.join("data/maps/Cave/script.scene");
    let scene = fs::read_to_string(&script).unwrap().replace(
        "@storyline(\"boss_fight\") {",
        "@storyline(\"boss_fight\") {\n        @command(\"heal\")",
    );
    fs::write(script, scene).unwrap();
    let project = LoadedProject::load(&root).unwrap();
    let mut game = RunnerGame::new(project, RunnerOptions::default()).unwrap();
    reach_boss(&mut game);
    let mut saved: serde_json::Value = serde_json::from_str(&game.export_save().unwrap()).unwrap();
    saved["party"] = serde_json::json!([{"id":"aria", "hp":0, "mp":0, "status":"poison"}]);
    assert!(game.import_save(&saved.to_string()));

    press_a(&mut game);
    let aria = &game.party_state().unwrap()[0];
    assert_eq!((aria.hp, aria.mp, &aria.status), (60, 20, &None));
    let page = game
        .dialogue_text()
        .expect("the scene continues after healing");
    assert!(page.contains("A wild Slime"), "{page}");
}

#[test]
fn lost_battle_triggers_whiteout_and_respawns_at_entry() {
    check_whiteout(None, "Town", (1, 1));
}

#[test]
fn scene_heal_point_survives_save_reload_and_whiteout() {
    check_whiteout(Some(|_| {}), "Cave", (3, 4));
}

#[test]
fn removed_heal_point_map_falls_back_to_the_entry_spawn() {
    check_whiteout(
        Some(|point| point["map"] = "OldCave".into()),
        "Town",
        (1, 1),
    );
}

#[test]
fn blocked_heal_point_falls_back_on_its_own_map() {
    check_whiteout(Some(|point| point["x"] = 99.into()), "Cave", (2, 3));
}

fn check_whiteout(
    edit_point: Option<fn(&mut serde_json::Value)>,
    expected_map: &str,
    expected_tile: (i32, i32),
) {
    let (_tmp, root) = demo_project("whiteout");
    if edit_point.is_some() {
        let script = root.join("data/maps/Cave/script.scene");
        let scene = fs::read_to_string(&script).unwrap().replace(
            "@trigger(map = \"Cave\", on_enter = true)",
            "@trigger(map = \"Cave\", on_enter = true)\n        @command(\"heal\")",
        );
        fs::write(script, scene).unwrap();
    }
    // An overwhelming Slime: faster, and its built-in Attack one-shots Aria.
    fs::write(
        root.join("data/monsters/slime.json"),
        r#"{
  "id": "slime",
  "name": "Slime",
  "hp": 200,
  "atk": 60,
  "def": 50,
  "spd": 99,
  "mp": 0,
  "element": "grass",
  "skills": []
}"#,
    )
    .unwrap();
    let project = LoadedProject::load(&root).expect("load demo project");
    let opts = RunnerOptions {
        rng_script: Some(vec![50, 100, 1]),
        ..RunnerOptions::default()
    };
    let mut game = RunnerGame::new(project, opts).expect("boot");
    reach_boss(&mut game);
    if let Some(edit) = edit_point {
        let save = game.export_save().unwrap();
        let mut doc: serde_json::Value = serde_json::from_str(&save).unwrap();
        assert_eq!(doc["healPoint"]["map"], "Cave");
        assert_eq!(
            (
                doc["healPoint"]["x"].as_i64(),
                doc["healPoint"]["y"].as_i64()
            ),
            (Some(3), Some(4))
        );
        edit(&mut doc["healPoint"]);
        let project = LoadedProject::load(&root).unwrap();
        game = RunnerGame::new(
            project,
            RunnerOptions {
                rng_script: Some(vec![50, 100, 1]),
                ..RunnerOptions::default()
            },
        )
        .unwrap();
        assert!(game.import_save(&doc.to_string()));
    }

    press_a(&mut game); // boss intro
    press_a(&mut game); // → battle
    let narration = auto_battle(&mut game);
    assert_eq!(
        narration.last(),
        Some(&"You lost the battle…".to_string()),
        "{narration:?}"
    );

    // The scene resumes with "lose": its post-lose text still plays…
    let page = game.dialogue_text().expect("post-lose text");
    assert!(page.contains("The Slime oozes onward"), "page: {page:?}");
    assert!(
        !game.whiteout_active(),
        "whiteout waits for the scene to finish"
    );

    // …then the whiteout: blackout first (no text yet), then the line.
    press_a(&mut game); // dismiss the post-lose text → scene finishes
    assert!(game.whiteout_active(), "whiteout armed");
    assert!(
        game.dialogue_text().is_none(),
        "blackout phase shows no text"
    );
    idle(&mut game, 35);
    let page = game.dialogue_text().expect("whiteout message");
    assert!(page.contains("Aria collapsed"), "page: {page:?}");

    // Dismissing the message lands the whiteout: party healed to full
    // (status cleared), player respawned, flags kept.
    press_a(&mut game);
    assert!(!game.whiteout_active());
    assert_eq!(game.current_map_id(), Some(expected_map));
    assert_eq!(game.player_tile(), expected_tile);
    let party = game.party_state().expect("party state");
    assert_eq!(party.len(), 1);
    assert_eq!((party[0].hp, party[0].mp), (60, 20), "healed to full");
    assert_eq!(party[0].status, None, "status cleared");
    assert!(game.flag("__played_main_Town"), "flags kept");
}

#[test]
fn whiteout_heals_only_when_project_has_no_maps() {
    let (tmp, root) = demo_project("maplesswo");
    // Dialogue-only boot: strip the maps; the entry scene runs a battle and
    // loses (same overwhelming Slime as above).
    fs::remove_dir_all(root.join("data/maps")).unwrap();
    fs::write(
        root.join("data/monsters/slime.json"),
        r#"{
  "id": "slime",
  "name": "Slime",
  "hp": 200,
  "atk": 60,
  "def": 50,
  "spd": 99,
  "mp": 0,
  "element": "grass",
  "skills": []
}"#,
    )
    .unwrap();
    fs::write(
        root.join("assets/scenes/main.scene"),
        r#"game_scene Main {
    @storylines {
        @command("startBattle", "slime")
        @speaker("Guide") {
            "That went badly."
        }
    }
}
"#,
    )
    .unwrap();
    let project = LoadedProject::load(&root).expect("load demo project");
    let opts = RunnerOptions {
        rng_script: Some(vec![50, 100, 1]),
        ..RunnerOptions::default()
    };
    let mut game = RunnerGame::new(project, opts).expect("boot");
    assert_eq!(game.current_map_id(), None);

    let narration = auto_battle(&mut game);
    assert_eq!(
        narration.last(),
        Some(&"You lost the battle…".to_string()),
        "{narration:?}"
    );
    // The post-lose text plays, then the whiteout heals in place.
    dismiss_dialogue(&mut game); // "That went badly."
    idle(&mut game, 35);
    let page = game.dialogue_text().expect("whiteout message");
    assert!(page.contains("collapsed"), "page: {page:?}");
    press_a(&mut game);
    assert_eq!(game.current_map_id(), None, "no maps: nowhere to return to");
    let party = game.party_state().expect("party state");
    assert_eq!((party[0].hp, party[0].mp), (60, 20), "healed to full");
    let _ = tmp;
}

#[test]
fn retained_inventory_party_and_shop_match_full_draws() {
    let (_tmp, mut game) = boot_from_hurt_save("menu-damage");
    let mut frames = frames::Frames::new();
    open_bag_at(&mut game, 0);
    frames.check(&mut game);
    for _ in 0..60 {
        frame(&mut game, 0);
        assert!(!frames.check(&mut game).present);
    }
    press(&mut game, GbButton::Down);
    let cursor = frames.check(&mut game);
    assert!(cursor.present && cursor.width == 8);
    press(&mut game, GbButton::B);
    press_a(&mut game); // Party
    frames.check(&mut game);
    assert!(!frames.check(&mut game).present);
    press(&mut game, GbButton::B);
    press(&mut game, GbButton::B);
    let (_shop, mut game) = open_shop("shop-damage");
    talk_to_guide(&mut game);
    assert!(game.shop_lines().is_some());
    frames.check(&mut game);
    press_a(&mut game); // Buy
    frames.check(&mut game);
    assert!(!frames.check(&mut game).present);
    press(&mut game, GbButton::Down);
    let cursor = frames.check(&mut game);
    assert!(cursor.present && cursor.width == 8);
    press_a(&mut game); // unaffordable shelf item changes the prompt
    assert!(frames.check(&mut game).present);
    assert!(!frames.check(&mut game).present);
}

fn tap(game: &mut RunnerGame, frames: &mut frames::Frames, x: f32, y: f32) {
    assert!(game.tap(x, y), "no target at ({x}, {y})");
    frame(game, 0);
    frames.check(game);
}

#[test]
fn touch_slot_picker_can_save_and_load_without_direction_buttons() {
    let (_tmp, mut game) = boot("touch-slots");
    dismiss_dialogue(&mut game);
    let mut frames = frames::Frames::new();
    game.set_touch_ui(true);
    press(&mut game, GbButton::Start);
    tap(&mut game, &mut frames, 160., 136.); // open picker
    tap(&mut game, &mut frames, 160., 104.); // save slot 2
    assert!(game.save_slots()[1].occupied);
    tap(&mut game, &mut frames, 160., 216.); // close receipt
    tap(&mut game, &mut frames, 160., 136.); // open picker
    tap(&mut game, &mut frames, 160., 216.); // switch to Load
    tap(&mut game, &mut frames, 160., 104.); // load slot 2
    assert!(game.can_open_menu());
}

#[test]
fn touch_pause_menu_and_bag_use_the_selected_item_once() {
    let (_tmp, mut game) = boot_from_hurt_save("touch-bag");
    let mut frames = frames::Frames::new();
    game.set_touch_ui(true);
    frames.check(&mut game);
    press(&mut game, GbButton::Start);
    frames.check(&mut game);
    assert!(!game.tap(42., 100.));
    assert!(game.tap(160., 104.));
    frame(&mut game, GbButton::Down.bit_mask()); // button takes priority
    assert_eq!(game.menu_lines().unwrap()[0], "Party");
    frames.check(&mut game);
    tap(&mut game, &mut frames, 160., 72.); // party
    assert!(game.menu_lines().unwrap()[0].starts_with("Aria"));
    tap(&mut game, &mut frames, 160., 216.); // equipment
    assert!(game.menu_lines().unwrap()[0].starts_with("weapon:"));
    tap(&mut game, &mut frames, 160., 216.); // next member
    tap(&mut game, &mut frames, 160., 168.); // back to party
    assert!(game.menu_lines().unwrap()[0].starts_with("Aria"));
    tap(&mut game, &mut frames, 160., 168.); // back
    tap(&mut game, &mut frames, 160., 104.); // bag
    tap(&mut game, &mut frames, 160., 104.); // potion
    assert!(!game.tap(160., 216.), "a prompt cannot use an item");
    tap(&mut game, &mut frames, 160., 104.); // Aria
    assert_eq!(game.party_state().unwrap()[0].hp, 60);
    assert_eq!(game.inventory().unwrap()["potion"], 1);
    assert!(!game.tap(160., 104.), "the receipt blocks other items");
    tap(&mut game, &mut frames, 160., 216.);
    tap(&mut game, &mut frames, 160., 168.); // back
    tap(&mut game, &mut frames, 160., 168.); // close
    assert!(game.menu_lines().is_none());
    assert_eq!(game.navigation_target(), None);
}

#[test]
fn touch_shop_notes_block_repeat_purchases_and_sales() {
    let (_tmp, mut game) = open_shop("touch-shop");
    let mut frames = frames::Frames::new();
    game.set_touch_ui(true);
    talk_to_guide(&mut game);
    frames.check(&mut game);
    tap(&mut game, &mut frames, 160., 104.); // buy
    tap(&mut game, &mut frames, 160., 136.); // unaffordable
    assert_eq!(game.money(), 100);
    assert!(!game.tap(160., 104.));
    tap(&mut game, &mut frames, 160., 216.);
    tap(&mut game, &mut frames, 160., 104.); // potion
    assert!(!game.tap(160., 104.));
    assert_eq!(game.money(), 80);
    tap(&mut game, &mut frames, 160., 216.);
    tap(&mut game, &mut frames, 160., 168.); // back
    tap(&mut game, &mut frames, 160., 136.); // sell
    tap(&mut game, &mut frames, 160., 136.); // potion
    assert_eq!(game.money(), 90);
    assert_eq!(game.inventory().unwrap()["potion"], 3);
    tap(&mut game, &mut frames, 160., 216.);
    tap(&mut game, &mut frames, 160., 168.); // back
    tap(&mut game, &mut frames, 160., 168.); // exit
    assert!(game.dialogue_text().unwrap().contains("Come again"));
}

#[test]
fn touch_battle_handles_back_skill_and_narration() {
    let (_tmp, mut game) = boot("touch-battle");
    let mut frames = frames::Frames::new();
    game.set_touch_ui(true);
    reach_boss(&mut game);
    press_a(&mut game);
    dismiss_dialogue(&mut game);
    frames.check(&mut game);
    assert!(!game.tap(160., 216.), "health bars are not buttons");
    tap(&mut game, &mut frames, 160., 104.); // fight
    assert_eq!(game.battle().unwrap().menu_items().len(), 4);
    tap(&mut game, &mut frames, 160., 168.); // back
    assert_eq!(game.battle().unwrap().menu_items()[0], "Fight");
    tap(&mut game, &mut frames, 160., 104.);
    tap(&mut game, &mut frames, 160., 72.); // Fire Bolt
    let battle = game.battle().unwrap();
    assert!(battle.player().mp < 20);
    assert!(battle.current_line().is_some());
    assert!(!game.tap(160., 72.));
    tap(&mut game, &mut frames, 160., 216.);
}

fn panel(game: &RunnerGame) -> serde_json::Value {
    serde_json::from_str(game.touch_panel(0).unwrap()).unwrap()
}

fn choose_panel(game: &mut RunnerGame, action: i32) {
    let revision = panel(game)["revision"].as_u64().unwrap() as u32;
    assert!(game.touch_panel(revision).is_none());
    assert!(
        game.panel_action(revision, action),
        "action {action} on {}",
        panel(game)
    );
    assert!(!game.panel_action(revision, action));
    frame(game, 0);
}

#[test]
fn external_menu_rejects_stale_invisible_and_cancelled_targets() {
    let (_tmp, mut game) = boot_from_hurt_save("panel-menu");
    game.enable_touch_panel();
    choose_panel(&mut game, -4);
    let menu = panel(&game);
    assert_eq!(menu["panel"]["kind"], "menu");
    let revision = menu["revision"].as_u64().unwrap() as u32;
    assert!(!game.tap(160., 104.));
    assert!(!game.panel_action(revision, i32::MAX));
    assert!(game.panel_action(revision, 1));
    game.cancel_pointer_input();
    frame(&mut game, 0);
    assert_eq!(panel(&game), menu);
    choose_panel(&mut game, 1);
    assert!(!game.panel_action(revision, 1));
    choose_panel(&mut game, -2);
    assert_eq!(panel(&game)["panel"], menu["panel"]);
}

#[test]
fn external_shop_and_battle_use_game_rules() {
    let (_tmp, mut game) = open_shop("panel-shop");
    game.enable_touch_panel();
    talk_to_guide(&mut game);
    choose_panel(&mut game, 0);
    choose_panel(&mut game, 1);
    assert_eq!(game.money(), 100);
    choose_panel(&mut game, -1);
    choose_panel(&mut game, 0);
    assert_eq!(game.money(), 80);
    assert_eq!(panel(&game)["panel"]["advance"], true);

    let (_tmp, mut game) = boot("panel-battle");
    game.enable_touch_panel();
    reach_boss(&mut game);
    press_a(&mut game);
    dismiss_dialogue(&mut game);
    choose_panel(&mut game, 0);
    choose_panel(&mut game, -2);
    choose_panel(&mut game, 0);
    assert!(panel(&game)["panel"]["rows"][1]
        .as_str()
        .unwrap()
        .contains("Fire Bolt"));
    choose_panel(&mut game, 1);
    assert!(game.battle().unwrap().player().mp < 20);
    assert_eq!(panel(&game)["panel"]["advance"], true);
    choose_panel(&mut game, -1);
}
