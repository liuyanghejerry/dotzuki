//! Integration tests for the `RunnerGame` runtime against the committed
//! fixture project (`tests/fixtures/demo/`): headless boot, the Town `main`
//! auto-play, the Town→Cave warp, and the Hermit's `ShowChoice` storyline.
//!
//! All tests drive the game windowless through the public
//! [`RunnerGame::update`]/[`RunnerGame::draw`] API with synthetic input — no
//! winit, no pixels. Tilesets are generated in code (see `fixture.rs`), so
//! no binary assets are committed.

#[path = "support/frames.rs"]
mod frames;
#[path = "support/performance.rs"]
mod performance;

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use dotzuki_engine::overworld::types::Direction;
use dotzuki_engine::render::{FrameBuffer, Rgba};
use dotzuki_engine::render_config::RenderConfig;
use dotzuki_renderer::input::{GbButton, InputState};
use dotzuki_runner::{run_headless, HeadlessOptions, LoadedProject, RunnerGame, RunnerOptions};

static NEXT_ID: AtomicU32 = AtomicU32::new(0);

/// Unique temp directory, removed on drop.
struct TestDir(PathBuf);

impl TestDir {
    fn new(test: &str) -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "dotzuki-runner-game-{test}-{}-{id}",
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

/// Flat colours of the four generated tiles (GIDs 1..=4) — mirrors fixture.rs.
const TILE_COLORS: [[u8; 4]; 4] = [
    [0xFF, 0x00, 0x00, 0xFF],
    [0x00, 0xFF, 0x00, 0xFF],
    [0x00, 0x00, 0xFF, 0xFF],
    [0xFF, 0xFF, 0x00, 0xFF],
];

/// Write a 64×16 `tileset.png` (four 16×16 flat-colour tiles, row-major).
fn write_tileset(map_dir: &Path) {
    let tile = 16u32;
    let mut img = image::RgbaImage::new(tile * 4, tile);
    for (i, &[r, g, b, a]) in TILE_COLORS.iter().enumerate() {
        for y in 0..tile {
            for x in 0..tile {
                img.put_pixel(i as u32 * tile + x, y, image::Rgba([r, g, b, a]));
            }
        }
    }
    img.save(map_dir.join("tileset.png")).unwrap();
}

/// Copy the committed fixture into a temp dir, generate tilesets, boot a game.
fn boot(test: &str) -> (TestDir, RunnerGame) {
    let tmp = TestDir::new(test);
    let root = tmp.path().join("demo");
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/demo");
    copy_dir(&fixture, &root);
    write_tileset(&root.join("data/maps/Town"));
    write_tileset(&root.join("data/maps/Cave"));
    let project = LoadedProject::load(&root).expect("load demo project");
    let game = RunnerGame::new(project, RunnerOptions::default()).expect("boot game");
    (tmp, game)
}

/// Update the game one frame with `mask` held (fresh InputState ⇒ every
/// non-zero frame also reads as a just-press).
fn frame(game: &mut RunnerGame, mask: u16) {
    let mut input = InputState::new();
    input.set_from_bitmask(mask);
    game.update(&input);
}

/// Run `n` frames with nothing held.
fn idle(game: &mut RunnerGame, n: u32) {
    for _ in 0..n {
        frame(game, 0);
    }
}

/// Single A press (one frame is enough: a fresh InputState is a just-press).
fn press_a(game: &mut RunnerGame) {
    frame(game, GbButton::A.bit_mask());
    idle(game, 1);
}

/// Press A until no textbox/choice is on screen (bounded, so a broken scene
/// fails loudly instead of hanging the test).
fn dismiss_dialogue(game: &mut RunnerGame) {
    for _ in 0..20 {
        if game.dialogue_text().is_none() && game.choice_options().is_none() {
            return;
        }
        press_a(game);
    }
    panic!("dialogue did not close after 20 A presses");
}

// ── (a) headless boot ───────────────────────────────────────────────────────

#[test]
fn headless_boot_renders_nonuniform_framebuffer() {
    let (_tmp, mut game) = boot("headless");
    let fb = run_headless(&mut game, &HeadlessOptions::default()).expect("headless run");

    assert_eq!(fb.width(), 320);
    assert_eq!(fb.height(), 240);
    let colors: HashSet<[u8; 4]> = fb
        .data
        .chunks_exact(4)
        .map(|px| [px[0], px[1], px[2], px[3]])
        .collect();
    assert!(
        colors.len() > 4,
        "framebuffer should not be uniform (got {} colours)",
        colors.len()
    );
}

// ── (b) Town main storyline auto-plays ──────────────────────────────────────

#[test]
fn town_main_storyline_autoplays_on_boot() {
    let (_tmp, mut game) = boot("main");

    // The boot dispatch plays the map scene's `main` immediately.
    let page = game
        .dialogue_text()
        .expect("main storyline shows a textbox");
    assert!(page.contains("Welcome to Town"), "page: {page:?}");

    // Advancing past it ends the scene and leaves the once-only flag set.
    dismiss_dialogue(&mut game);
    assert!(game.flag("__played_main_Town"));
    assert!(game.dialogue_text().is_none());

    // …and it does not replay on its own afterwards.
    idle(&mut game, 10);
    assert!(game.dialogue_text().is_none());
}

#[test]
fn a_map_without_an_opening_accepts_navigation_and_adjacent_talk() {
    let (tmp, _) = boot("free-exploration");
    let root = tmp.path().join("demo");
    fs::remove_file(root.join("data/maps/Town/script.scene")).unwrap();
    let mut game = RunnerGame::new(
        LoadedProject::load(&root).unwrap(),
        RunnerOptions::default(),
    )
    .unwrap();

    assert!(game.dialogue_text().is_none());
    assert!(!game.interact_at(2000, -1000));
    assert!(!game.walk_to_tile(-1, -1));
    assert!(game.walk_to_tile(1, 1));
    idle(&mut game, 45);
    assert_eq!(game.player_tile(), (1, 1));
    assert!(game.interact_at(2, 1));
    assert!(game.dialogue_text().unwrap().contains("Welcome to Town"));
    assert!(!game.walk_to_tile(0, 1));
    assert!(!game.interact_at(2, 1));
}

// ── (c) walking onto the warp tile switches maps ────────────────────────────

#[test]
fn stepping_on_warp_tile_loads_cave() {
    let (_tmp, mut game) = boot("warp");
    dismiss_dialogue(&mut game); // Town main
    assert_eq!(game.current_map_id(), Some("Town"));
    // Spawn: map centre scanned outward — (2,1) is the Guide's tile, so the
    // player lands on (1,1), one step right of the (0,1) warp.
    assert_eq!(game.player_tile(), (1, 1));

    // Walk left onto the warp (8 frames/step), then let the fade play out.
    for _ in 0..8 {
        frame(&mut game, GbButton::Left.bit_mask());
    }
    idle(&mut game, 2 * 10 + 2); // fade out + fade in

    assert_eq!(game.current_map_id(), Some("Cave"));
    assert_eq!(game.player_tile(), (3, 4), "warp dest from objects.json");
    // Entering Cave fires its on_enter route.
    let page = game.dialogue_text().expect("cave_enter on_enter plays");
    assert!(page.contains("cold wind"), "page: {page:?}");
}

// ── (d) ShowChoice resolves with the selected index ─────────────────────────

#[test]
fn hermit_choice_sets_flag_for_selected_branch() {
    let (_tmp, mut game) = boot("choice");
    dismiss_dialogue(&mut game); // Town main
    for _ in 0..8 {
        frame(&mut game, GbButton::Left.bit_mask());
    }
    idle(&mut game, 2 * 10 + 2);
    dismiss_dialogue(&mut game); // cave_enter
    assert_eq!(game.current_map_id(), Some("Cave"));

    // Stand below the Hermit (2,2), face up, talk.
    game.debug_place(2, 3, Direction::Up);
    press_a(&mut game);
    let page = game.dialogue_text().expect("hermit speaks");
    assert!(page.contains("torch"), "page: {page:?}");
    press_a(&mut game);

    // Choice menu: two options; pick "Leave it" (index 1) → no flag.
    let options = game.choice_options().expect("choice menu open").to_vec();
    assert_eq!(options, vec!["Take it".to_string(), "Leave it".to_string()]);
    frame(&mut game, GbButton::Down.bit_mask());
    idle(&mut game, 1);
    press_a(&mut game); // confirm
    dismiss_dialogue(&mut game); // "Suit yourself."
    assert!(!game.flag("TOOK_TORCH"), "declining sets no flag");

    // Talk again, pick "Take it" (index 0) → the branch's setFlag lands.
    press_a(&mut game);
    press_a(&mut game); // past the question text → choice menu
    assert!(game.choice_options().is_some());
    press_a(&mut game); // confirm index 0
    dismiss_dialogue(&mut game); // "Wise choice."
    assert!(game.flag("TOOK_TORCH"), "accepting sets TOOK_TORCH");
}

#[test]
fn touch_dialogue_choices_and_adjacent_talk_respect_the_visible_screen() {
    let (_tmp, mut game) = boot("touch-story");
    let mut frames = frames::Frames::new();
    assert!(!game.tap(160., 216.), "desktop clicks stay map-only");
    game.set_touch_ui(true);
    frames.check(&mut game);
    for (x, y) in [(0., 191.99), (320., 212.), (1., 240.), (f32::NAN, 216.)] {
        assert!(!game.tap(x, y));
    }
    assert!(game.tap(0., 192.));
    frame(&mut game, 0);
    assert!(game.tap(136., 120.)); // warp
    idle(&mut game, 10);
    assert!(!game.tap(160., 216.), "warp owns input");
    idle(&mut game, 25);
    assert_eq!(game.current_map_id(), Some("Cave"));
    assert!(game.tap(319.99, 239.99));
    frame(&mut game, 0);
    game.debug_place(2, 3, Direction::Down);
    assert_eq!(game.npc_at_pixel(160., 112.), Some((2, 2)));
    assert!(game.tap(160., 112.));
    frame(&mut game, 0);
    assert!(game.dialogue_text().unwrap().contains("torch"));
    frames.check(&mut game);
    assert!(game.tap(160., 215.));
    assert!(!game.tap(160., 215.), "one action per tick");
    frame(&mut game, 0);
    assert!(frames.check(&mut game).present);
    assert!(!game.tap(160., 215.), "the prompt is not a choice");
    assert!(!game.tap(32., 132.));
    assert!(game.tap(160., 168.));
    game.cancel_pointer_input();
    frame(&mut game, 0);
    assert!(!frames.check(&mut game).present);
    assert_eq!(game.choice_menu().unwrap().1, 0);
    assert!(game.tap(160., 168.)); // second row, with the cursor still on the first
    frame(&mut game, 0);
    assert!(game.dialogue_text().unwrap().contains("Suit yourself"));
    assert!(frames.check(&mut game).present);
    assert!(game.tap(160., 215.));
    frame(&mut game, 0);
    assert!(!game.flag("TOOK_TORCH"));
    assert_eq!(game.navigation_target(), None);
}

// ── (e) stair tiles move the player between elevation levels ───────────────

#[test]
fn stairs_change_player_elevation() {
    let tmp = TestDir::new("stairs");
    let root = tmp.path().join("demo");
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/demo");
    copy_dir(&fixture, &root);
    write_tileset(&root.join("data/maps/Town"));
    write_tileset(&root.join("data/maps/Cave"));
    // Rewrite Town as a two-level map: an ascend stair (GID 1) at (0,1) and
    // a descend stair (GID 2) at (1,1); no NPCs/warps to interfere.
    fs::write(
        root.join("data/maps/Town/map.tmx.json"),
        r#"{
  "width": 4, "height": 3, "tilewidth": 16, "tileheight": 16,
  "layers": [
    { "name": "ground", "width": 4, "height": 3, "data": [1,1,1,1, 1,1,1,1, 1,1,1,1] },
    { "name": "collision", "width": 4, "height": 3, "data": [1,1,1,1, 0,0,0,1, 1,1,1,1] },
    { "name": "collision1", "width": 4, "height": 3, "data": [1,1,1,1, 0,0,0,1, 1,1,1,1] },
    { "name": "stairs", "width": 4, "height": 3, "data": [0,0,0,0, 1,2,0,0, 0,0,0,0] }
  ],
  "tilesets": [
    { "firstgid": 1, "name": "demo", "tilewidth": 16, "tileheight": 16, "tilecount": 4 }
  ]
}"#,
    )
    .unwrap();
    fs::write(root.join("data/maps/Town/objects.json"), "{}").unwrap();

    let project = LoadedProject::load(&root).expect("load demo project");
    let mut game = RunnerGame::new(project, RunnerOptions::default()).expect("boot game");
    dismiss_dialogue(&mut game); // Town main
    game.debug_place(1, 1, Direction::Down);
    assert_eq!(game.player_elevation(), 0, "spawns on the ground level");

    // Walk left onto the ascend stair → level 1.
    for _ in 0..8 {
        frame(&mut game, GbButton::Left.bit_mask());
    }
    assert_eq!(game.player_tile(), (0, 1));
    assert_eq!(game.player_elevation(), 1, "GID 1 ascends one level");

    // Walk right onto the descend stair → back to the ground.
    for _ in 0..8 {
        frame(&mut game, GbButton::Right.bit_mask());
    }
    assert_eq!(game.player_tile(), (1, 1));
    assert_eq!(game.player_elevation(), 0, "GID 2 descends one level");
    // Click an ascend stair, then replace the destination before arrival.
    assert!(game.click_to_move(136.0, 120.0));
    frame(&mut game, 0);
    assert!(game.click_to_move(152.0, 120.0));
    idle(&mut game, 40);
    assert_eq!(game.player_tile(), (1, 1));
    assert_eq!(game.player_elevation(), 0);
    assert_eq!(game.navigation_target(), None);
    assert!(game.click_to_move(136.0, 120.0));
    idle(&mut game, 20);
    assert_eq!(game.player_tile(), (0, 1));
    assert_eq!(game.player_elevation(), 1);
    assert_eq!(game.navigation_target(), None);
    assert!(game.click_to_move(136.0, 120.0)); // current stair tile is a stop request
    idle(&mut game, 20);
    assert_eq!(game.player_tile(), (0, 1));
    assert_eq!(game.player_elevation(), 1);
    assert_eq!(game.navigation_target(), None);
}

// ── (f) signs: face + A reads the sign text ─────────────────────────────────

#[test]
fn facing_a_sign_and_pressing_a_reads_it() {
    let (_tmp, mut game) = boot("sign");
    dismiss_dialogue(&mut game); // Town main

    // The Town sign is at (1,1); stand below it, face up, read.
    game.debug_place(1, 2, Direction::Up);
    press_a(&mut game);
    let page = game.dialogue_text().expect("sign text shows");
    assert!(page.contains("You are standing in Town"), "page: {page:?}");
    dismiss_dialogue(&mut game);
    assert!(game.dialogue_text().is_none());

    // Facing a sign-less tile, A does nothing.
    game.debug_place(3, 3, Direction::Up);
    press_a(&mut game);
    assert!(game.dialogue_text().is_none());
}

// ── dialogue-only boot (project without maps) ───────────────────────────────

#[test]
fn mapless_project_boots_dialogue_only() {
    let tmp = TestDir::new("mapless");
    let root = tmp.path().join("demo");
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/demo");
    copy_dir(&fixture, &root);
    // Strip every map: only the story scene remains.
    fs::remove_dir_all(root.join("data/maps")).unwrap();

    let project = LoadedProject::load(&root).expect("load");
    let mut game = RunnerGame::new(project, RunnerOptions::default()).expect("boot");
    assert_eq!(game.current_map_id(), None);

    // The entry scene's main runs, then the game idles without panicking.
    let page = game.dialogue_text().expect("entry scene text");
    assert!(
        page.contains("Welcome to the demo project"),
        "page: {page:?}"
    );
    dismiss_dialogue(&mut game);
    idle(&mut game, 30);

    let mut fb = FrameBuffer::new(RenderConfig::new(320, 240), Rgba::BLACK);
    game.draw(&mut fb); // must not panic without a map

    // Regression: Idle must survive further updates (update() replaces the
    // mode with Overworld while dispatching) — the end card stays on screen.
    idle(&mut game, 30);
    let mut fb = FrameBuffer::new(RenderConfig::new(320, 240), Rgba::BLACK);
    game.draw(&mut fb);
    let colors: HashSet<[u8; 4]> = fb
        .data
        .chunks_exact(4)
        .map(|px| [px[0], px[1], px[2], px[3]])
        .collect();
    assert!(
        colors.len() > 2,
        "end card should render text, got {colors:?}"
    );
}

// Click navigation runs through the same update/draw loop as native/Web/mobile.
fn navigation_game(name: &str) -> (TestDir, RunnerGame) {
    let (tmp, mut game) = boot(name);
    dismiss_dialogue(&mut game);
    let dir = tmp.path().join("demo/data/maps/Town");
    let mut collision = vec![0; 20 * 15];
    for y in 0..7 {
        collision[y * 20 + 5] = 1;
    }
    let map = serde_json::json!({
        "width":20, "height":15, "tilewidth":16, "tileheight":16,
        "layers":[
            {"name":"ground", "width":20,"height":15,"data":vec![1;300]},
            {"name":"collision", "width":20,"height":15,"data":collision}
        ],
        "tilesets":[{"firstgid":1,"name":"demo","tilewidth":16,"tileheight":16,"tilecount":4}]
    });
    fs::write(dir.join("map.tmx.json"), map.to_string()).unwrap();
    fs::write(
        dir.join("objects.json"),
        r#"{"npcs":[{"id":1,"x":4,"y":7}]}"#,
    )
    .unwrap();
    assert!(game.reload_current_map());
    game.debug_place(3, 3, Direction::Down);
    (tmp, game)
}

#[test]
fn click_walk_detours_around_wall_and_npc_then_stops() {
    let (_tmp, mut game) = navigation_game("click-detour");
    assert!(game.click_to_move(7.0 * 16.0 + 8.0, 3.0 * 16.0 + 8.0));
    let mut saw_detour = false;
    for _ in 0..240 {
        frame(&mut game, 0);
        let (x, y) = game.player_tile();
        assert!(!(x == 5 && y < 7), "must not enter wall");
        assert_ne!((x, y), (4, 7), "must not enter NPC tile");
        saw_detour |= y >= 7;
    }
    assert!(saw_detour);
    assert_eq!(game.player_tile(), (7, 3));
    assert_eq!(game.navigation_target(), None);
    idle(&mut game, 40);
    assert_eq!(game.player_tile(), (7, 3));
}

#[test]
fn click_replacement_waits_for_step_and_manual_input_cancels() {
    let (_tmp, mut game) = navigation_game("click-replace");
    assert!(game.click_to_move(3.0 * 16.0 + 8.0, 8.0 * 16.0 + 8.0));
    frame(&mut game, 0); // target tile is already (3,4), pixels are still moving
    assert_eq!(game.player_tile(), (3, 4));
    assert!(game.click_to_move(1.0 * 16.0 + 8.0, 4.0 * 16.0 + 8.0));
    idle(&mut game, 60);
    assert_eq!(game.player_tile(), (1, 4));
    assert_eq!(game.navigation_target(), None);
    assert!(game.click_to_move(3.0 * 16.0 + 8.0, 8.0 * 16.0 + 8.0));
    frame(&mut game, GbButton::Up.bit_mask());
    idle(&mut game, 40);
    assert_eq!(game.player_tile(), (1, 3));
    assert_eq!(game.navigation_target(), None);
}

#[test]
fn unreachable_click_flashes_and_modal_or_invalid_clicks_do_not_walk() {
    let (_tmp, mut game) = navigation_game("click-reject");
    for point in [
        (f32::NAN, 1.0),
        (1.0, f32::INFINITY),
        (-1.0, 0.0),
        (320.0, 0.0),
        (0.0, 240.0),
    ] {
        assert!(!game.click_to_move(point.0, point.1));
    }
    assert!(game.click_to_move(5.0 * 16.0 + 8.0, 3.0 * 16.0 + 8.0));
    frame(&mut game, 0);
    let mut fb = FrameBuffer::new(RenderConfig::new(320, 240), Rgba::BLACK);
    game.draw(&mut fb);
    assert_eq!(fb.get_pixel(82, 50), Some(Rgba::rgb(255, 80, 80)));
    assert_eq!(game.navigation_target(), None);
    idle(&mut game, 50);
    assert_eq!(game.player_tile(), (3, 3));
    assert!(game.click_to_move(24.0, 56.0));
    frame(&mut game, GbButton::Start.bit_mask());
    assert_eq!(game.navigation_target(), None);
    assert!(!game.click_to_move(24.0, 56.0));
    frame(&mut game, GbButton::B.bit_mask());
    idle(&mut game, 50);
    assert_eq!(game.player_tile(), (3, 3));
}

#[test]
fn click_on_warp_preserves_transition_and_cancels_route() {
    let (_tmp, mut game) = boot("click-warp");
    assert!(!game.click_to_move(136.0, 120.0), "dialogue owns input");
    dismiss_dialogue(&mut game);
    // Town is 64x48, centered in the 320x240 framebuffer: origin (128,96).
    assert!(game.click_to_move(136.0, 120.0));
    idle(&mut game, 40);
    assert_eq!(game.current_map_id(), Some("Cave"));
    assert_eq!(game.navigation_target(), None);
    assert!(game.dialogue_text().is_some());
}

#[test]
fn click_snapshot_survives_camera_scroll_and_cancel_does_not_teleport() {
    let (tmp, mut game) = navigation_game("click-scroll");
    let path = tmp.path().join("demo/data/maps/Town/map.tmx.json");
    let mut map: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    map["width"] = 40.into();
    for layer in map["layers"].as_array_mut().unwrap() {
        layer["width"] = 40.into();
        let gid = if layer["name"] == "ground" { 1 } else { 0 };
        layer["data"] = serde_json::json!(vec![gid; 600]);
    }
    fs::write(path, map.to_string()).unwrap();
    assert!(game.reload_current_map());
    game.debug_place(20, 3, Direction::Right); // camera x = 168
    assert!(game.click_to_move(224.0, 56.0)); // world x 392 => tile 24
    idle(&mut game, 60);
    assert_eq!(game.player_tile(), (24, 3));
    assert!(game.click_to_move(224.0, 56.0)); // a new world destination
    frame(&mut game, 0);
    game.cancel_navigation();
    idle(&mut game, 60);
    assert_eq!(
        game.player_tile(),
        (25, 3),
        "finish only the already started step"
    );
}

#[test]
fn retained_frames_match_complete_frames_and_bound_every_change() {
    use dotzuki_engine::render::DirtyRegion;
    let (tmp, mut game) = navigation_game("retained");
    let map_path = tmp.path().join("demo/data/maps/Town/map.tmx.json");
    let mut map: serde_json::Value = serde_json::from_slice(&fs::read(&map_path).unwrap()).unwrap();
    let mut tiles = vec![0; 300];
    tiles[3 * 20 + 4] = 3;
    map["layers"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "name":"overhang","width":20,"height":15,"data":tiles,
            "properties":[{"name":"level","type":"int","value":1}]
        }));
    fs::write(&map_path, map.to_string()).unwrap();
    assert!(game.reload_current_map());
    let mut retained = FrameBuffer::new(RenderConfig::new(320, 240), Rgba::BLACK);
    let mut reference = retained.clone();
    let full = DirtyRegion::full(320, 240);
    let mut check = |g: &mut RunnerGame| {
        let before = retained.data.clone();
        let damage = g.draw_retained(&mut retained);
        g.draw(&mut reference);
        assert_eq!(
            retained
                .data
                .iter()
                .zip(&reference.data)
                .position(|(a, b)| a != b),
            None,
            "damage {damage:?}"
        );
        assert_eq!(retained.dirty_region, damage);
        for (i, (a, b)) in before
            .chunks_exact(4)
            .zip(retained.data.chunks_exact(4))
            .enumerate()
        {
            if a != b {
                assert!(
                    damage.contains_pixel((i % 320) as u32, (i / 320) as u32),
                    "pixel {i} outside {damage:?}"
                );
            }
        }
        damage
    };
    assert_eq!(check(&mut game), full);
    frame(&mut game, 0);
    assert!(!check(&mut game).present);
    assert!(game.click_to_move(4.5 * 16.0, 3.5 * 16.0));
    let mut local = false;
    for _ in 0..18 {
        frame(&mut game, 0);
        let damage = check(&mut game);
        local |= damage.present && damage.width < 80 && damage.height < 48;
    }
    assert!(
        local,
        "walking and the destination marker must produce local damage"
    );
    frame(&mut game, GbButton::Start.bit_mask());
    let opened = check(&mut game);
    assert!(opened.present && opened.height < 100);
    frame(&mut game, 0);
    assert!(!check(&mut game).present);
    frame(&mut game, GbButton::Down.bit_mask());
    let cursor = check(&mut game);
    assert!(cursor.present && cursor.width == 8 && cursor.height <= 25);
    frame(&mut game, GbButton::B.bit_mask());
    assert_eq!(check(&mut game), opened);
    fs::write(
        map_path.with_file_name("objects.json"),
        r#"{"npcs":[{"id":3,"x":12,"y":9}]}"#,
    )
    .unwrap();
    assert!(game.reload_current_map());
    assert_eq!(check(&mut game), full);
    let mut fresh = FrameBuffer::new(RenderConfig::new(320, 240), Rgba::TRANSPARENT);
    assert_eq!(game.draw_retained(&mut fresh), full);
    assert_eq!(fresh.data, reference.data);
}

fn set_up_scrolling_map(tmp: &TestDir, game: &mut RunnerGame) {
    let path = tmp.path().join("demo/data/maps/Town/map.tmx.json");
    let mut map: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    map["width"] = 40.into();
    map["height"] = 30.into();
    for layer in map["layers"].as_array_mut().unwrap() {
        layer["width"] = 40.into();
        layer["height"] = 30.into();
        let ground = layer["name"] == "ground";
        layer["data"] = (0..1200)
            .map(|i| if ground { 1 + (i + i / 40) % 4 } else { 0 })
            .collect::<Vec<_>>()
            .into();
    }
    fs::write(path, map.to_string()).unwrap();
    assert!(game.reload_current_map());
    game.debug_place(20, 15, Direction::Right);
}

#[test]
fn retained_scrolling_matches_full_frames_in_every_direction() {
    let (tmp, mut game) = navigation_game("scroll-pixels");
    set_up_scrolling_map(&tmp, &mut game);
    let mut frames = frames::Frames::new();
    frames.check(&mut game);
    for (x, y) in [(208., 120.), (160., 168.), (112., 120.), (160., 72.)] {
        assert!(game.click_to_move(x, y));
        for _ in 0..40 {
            frame(&mut game, 0);
            frames.check(&mut game);
        }
    }
    // Draws can be skipped through a corner in a route (both axes shifted).
    assert!(game.click_to_move(208., 168.));
    idle(&mut game, 48);
    frames.check(&mut game);
}

#[test]
fn external_story_panel_survives_relayout_and_commits_only_the_current_choice() {
    fn snapshot(game: &RunnerGame) -> serde_json::Value {
        serde_json::from_str(game.touch_panel(0).unwrap()).unwrap()
    }
    fn advance(game: &mut RunnerGame) {
        let state = snapshot(game);
        assert_eq!(state["panel"]["text"], game.dialogue_text().unwrap());
        assert!(game.panel_action(state["revision"].as_u64().unwrap() as u32, -1));
        frame(game, 0);
    }
    let (_tmp, mut game) = boot("panel-story");
    let mut frames = frames::Frames::new();
    game.enable_touch_panel();
    advance(&mut game);
    assert!(game.tap(136., 120.));
    idle(&mut game, 35);
    advance(&mut game);
    game.debug_place(2, 3, Direction::Down);
    assert!(game.tap(160., 112.));
    frame(&mut game, 0);
    advance(&mut game);
    frames.check(&mut game);
    let choice = snapshot(&game);
    assert_eq!(choice["panel"]["kind"], "choice");
    assert_eq!(choice["panel"]["rows"].as_array().unwrap().len(), 2);
    let revision = choice["revision"].as_u64().unwrap() as u32;
    assert!(!game.tap(160., 168.));
    assert!(game.panel_action(revision, 1));
    game.cancel_pointer_input();
    game.enable_touch_panel();
    frame(&mut game, 0);
    assert!(game.touch_panel(revision).is_none());
    assert!(game.panel_action(revision, 1));
    frame(&mut game, 0);
    frames.check(&mut game);
    assert!(!game.panel_action(revision, 1));
    assert!(game.dialogue_text().unwrap().contains("Suit yourself"));
    assert!(!game.flag("TOOK_TORCH"));
}
