//! Comprehensive integration tests for Direction 1:
//! - Zero-Rust Battle Visuals (PNG sprites, multi-frame horizontal strips,
//!   smooth HP/MP bar tweening, hit flash/shake, elemental VFX, entry wipe)
//! - Level-up `learnset` skill unlocking, `startWildBattle` level override,
//!   equipment `effect` RON filtering + multiple passive effects, scrollable
//!   `MenuView::Party` (>3 members), net stat delta swap previews, and
//!   multi-party battle item target picker
//! - Optional boot Title Screen (`New Game` / 3-slot `Continue` / `Options`),
//!   declarative map/battle/victory BGM + overworld resume, loop points &
//!   BGM/SFX volume controls
//! - Configurable `screenWidth`/`screenHeight`, auto-detected walk sheets,
//!   `.gui` `ImageRegistry`, Tiled tile animations, overworld weather & ambient
//!   tint, dialogue portraits, `@trigger(coords = ...)` step triggers,
//!   autonomous NPC `wander`/`patrol` + `sightRange` LOS encounters,
//!   cross-`@storyline` subroutine calls & `{var}` persistent fallback
//! - Flagship `examples/vertical-slice` end-to-end headless playthrough &
//!   rendered framebuffer verification.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use dotzuki_engine::overworld::types::Direction;
use dotzuki_engine::render::{FrameBuffer, Rgba};
use dotzuki_engine::render_config::RenderConfig;
use dotzuki_renderer::input::{GbButton, InputState};
use dotzuki_runner::battle::{BattleSetup, ScriptedRng, Side, VfxKind};
use dotzuki_runner::{
    run_headless, HeadlessOptions, LoadedProject, MemoryFiles, RunnerAudio, RunnerGame,
    RunnerOptions,
};

static NEXT_ID: AtomicU32 = AtomicU32::new(0);

struct TestDir(PathBuf);

impl TestDir {
    fn new(label: &str) -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::SeqCst);
        let dir =
            std::env::temp_dir().join(format!("dotzuki-dir1-{label}-{}-{id}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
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

fn png_bytes(w: u32, h: u32, mut paint: impl FnMut(u32, u32) -> [u8; 4]) -> Vec<u8> {
    let mut img = image::RgbaImage::new(w, h);
    for y in 0..h {
        for x in 0..w {
            img.put_pixel(x, y, image::Rgba(paint(x, y)));
        }
    }
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut out, image::ImageFormat::Png)
        .unwrap();
    out.into_inner()
}

fn flat_tileset_png() -> Vec<u8> {
    png_bytes(64, 16, |x, _y| match x / 16 {
        0 => [0x38, 0x98, 0x48, 0xFF],
        1 => [0x20, 0x60, 0xB8, 0xFF],
        2 => [0x40, 0xA0, 0xF0, 0xFF],
        _ => [0xC0, 0xA0, 0x70, 0xFF],
    })
}

fn simple_tmx(w: u32, h: u32, music: Option<&str>, animated: bool) -> Vec<u8> {
    let mut ground = vec![1u32; (w * h) as usize];
    if animated && ground.len() > 2 {
        ground[1] = 2; // GID 2 animates between GID 2 and GID 3
    }
    let collision = vec![0u32; (w * h) as usize];
    let props = match music {
        Some(m) => serde_json::json!([{ "name": "music", "type": "string", "value": m }]),
        None => serde_json::json!([]),
    };
    let tiles = if animated {
        serde_json::json!([
            {
                "id": 1,
                "animation": [
                    { "tileid": 1, "duration": 200 },
                    { "tileid": 2, "duration": 200 }
                ]
            }
        ])
    } else {
        serde_json::json!([])
    };
    serde_json::to_vec(&serde_json::json!({
        "width": w,
        "height": h,
        "tilewidth": 16,
        "tileheight": 16,
        "properties": props,
        "layers": [
            { "name": "ground", "width": w, "height": h, "data": ground, "visible": true, "opacity": 1.0 },
            { "name": "collision", "width": w, "height": h, "data": collision, "visible": false, "opacity": 1.0 }
        ],
        "tilesets": [
            {
                "firstgid": 1,
                "name": "ts",
                "tilewidth": 16,
                "tileheight": 16,
                "tilecount": 4,
                "tiles": tiles
            }
        ]
    }))
    .unwrap()
}

fn chip_track(id: &str, kind: &str, pitch: u8, looping: bool) -> Vec<u8> {
    let term = if looping {
        serde_json::json!({ "type": "sound_loop", "count": 0, "offset": 0 })
    } else {
        serde_json::json!({ "type": "sound_ret" })
    };
    serde_json::to_vec(&serde_json::json!({
        "id": id,
        "kind": kind,
        "tempo": 240,
        "channels": [
            {
                "hw": "pulse1",
                "commands": [
                    { "type": "note_type", "speed": 8, "param": 190 },
                    { "type": "octave", "value": 4 },
                    { "type": "note", "pitch": pitch, "length": 4 },
                    term
                ]
            }
        ]
    }))
    .unwrap()
}

fn step_frame(game: &mut RunnerGame, mask: u16) {
    let mut input = InputState::new();
    input.set_from_bitmask(mask);
    game.update(&input);
}

fn press_btn(game: &mut RunnerGame, btn: GbButton) {
    step_frame(game, btn.bit_mask());
    step_frame(game, 0);
}

fn dismiss_all_text(game: &mut RunnerGame) {
    for _ in 0..40 {
        if game.dialogue_text().is_none() && game.choice_options().is_none() {
            return;
        }
        press_btn(game, GbButton::A);
    }
    panic!("text did not finish within 40 A presses");
}

// ── 1. Battle Sprites, Multi-frame Strips, Tweening, VFX & Entry Wipe ───────

#[test]
fn battle_sprites_strips_tweening_vfx_and_entry_transition() {
    let mut files = HashMap::new();
    files.insert(
        ".dotzuki-editor.json".into(),
        serde_json::to_vec(&serde_json::json!({
            "name": "Battle Visuals",
            "dataRoot": "./data",
            "gfxRoot": "./gfx",
            "activities": [{
                "id": "data",
                "type": "data",
                "enabled": true,
                "config": {
                    "tables": [
                        { "id": "heroes", "dir": "heroes", "fields": ["name", "hp", "atk", "def", "spd", "mp", "skills"] },
                        { "id": "monsters", "dir": "monsters", "fields": ["name", "hp", "atk", "def", "spd", "mp", "skills"] },
                        { "id": "spells", "dir": "spells", "fields": ["name", "type", "power", "element", "mpCost"] }
                    ]
                }
            }],
            "battle": {
                "party": { "table": "heroes" },
                "enemies": { "table": "monsters" },
                "skills": { "table": "spells" },
                "resource": "mp"
            }
        }))
        .unwrap(),
    );
    files.insert(
        "data/heroes/aria.json".into(),
        br#"{"id":"aria","name":"Aria","hp":80,"atk":18,"def":12,"spd":16,"mp":25,"skills":["ember"]}"#.to_vec(),
    );
    files.insert(
        "data/monsters/slime.json".into(),
        br#"{"id":"slime","name":"Slime","hp":120,"atk":8,"def":8,"spd":5,"mp":0,"skills":["ember"]}"#.to_vec(),
    );
    files.insert(
        "data/spells/ember.json".into(),
        br#"{"id":"ember","name":"Ember","type":"attack","power":40,"element":"fire","mpCost":4}"#
            .to_vec(),
    );
    // Single-frame hero back sprite (24x24, semi-transparent halo + bright cyan core).
    files.insert(
        "gfx/battle/aria_back.png".into(),
        png_bytes(24, 24, |x, y| {
            if (6..18).contains(&x) && (6..18).contains(&y) {
                [0x10, 0xE8, 0xF8, 0xFF]
            } else {
                [0x10, 0xE8, 0xF8, 0x80]
            }
        }),
    );
    // 2-frame horizontal strip enemy sprite (64x32 => frame_count == 2, frame_w == 32).
    files.insert(
        "gfx/battle/slime.png".into(),
        png_bytes(64, 32, |x, _y| {
            if x < 32 {
                [0x30, 0xF0, 0x60, 0xFF]
            } else {
                [0xF8, 0x50, 0x30, 0xFF]
            }
        }),
    );

    let project = LoadedProject::load_with_files(Arc::new(MemoryFiles::new(files))).unwrap();
    let setup = BattleSetup::from_project(&project).unwrap();
    let mut battle = setup
        .start(
            "slime",
            Box::new(ScriptedRng::new(vec![0, 10, 0, 50, 10, 1])),
        )
        .unwrap();

    assert_eq!(battle.player().sprite.as_ref().unwrap().frame_count, 1);
    assert_eq!(battle.enemy().sprite.as_ref().unwrap().frame_count, 2);
    assert_eq!(battle.entry_transition_frames(), 18);

    // Draw during entry wipe and verify non-blank framebuffer.
    let mut fb = FrameBuffer::new(RenderConfig::new(320, 240), Rgba::BLACK);
    battle.draw(&mut fb);
    assert!(fb.data.chunks_exact(4).any(|p| p[0] > 200 && p[1] > 200));

    // Fight -> Ember (crit + fire VFX).
    let mut a_in = InputState::new();
    a_in.set_from_bitmask(GbButton::A.bit_mask());
    battle.update(&a_in); // Root -> Fight
    battle.update(&a_in); // Skills -> Ember

    assert_eq!(battle.active_vfx(), Some(VfxKind::Fire));
    let actual_enemy_hp = battle.enemy().hp as f32;
    assert!(actual_enemy_hp < 120.0);
    // Smooth HP tweening: displayed_hp lags behind the instant drop and drains smoothly!
    let disp_initial = battle.displayed_hp(Side::Enemy);
    assert!(
        disp_initial > actual_enemy_hp + 5.0,
        "expected gradual HP tween, got disp={disp_initial} vs actual={actual_enemy_hp}"
    );
    battle.draw(&mut fb);

    let idle = InputState::new();
    for _ in 0..40 {
        battle.update(&idle);
    }
    assert!(
        (battle.displayed_hp(Side::Enemy) - actual_enemy_hp).abs() < 0.5,
        "HP bar must converge smoothly to actual HP"
    );
}

// ── 2. Object-map Learnset Format & draw_blob Fallback ──────────────────────

#[test]
fn object_map_learnset_format_and_draw_blob_fallback() {
    let rec = serde_json::json!({
        "learnset": {
            "2": ["guard-stance"],
            "4": "fire-bolt"
        }
    });
    let entries = dotzuki_runner::battle::parse_learnset_entries(&rec);
    assert_eq!(
        entries,
        vec![
            (2, "guard-stance".to_string()),
            (4, "fire-bolt".to_string())
        ]
    );

    // Project with NO gfx/ PNGs falls back to draw_blob cleanly without errors.
    let project =
        LoadedProject::load_with_files(Arc::new(MemoryFiles::new(build_wild_test_files())))
            .unwrap();
    let setup = BattleSetup::from_project(&project).unwrap();
    let battle = setup
        .start("slime", Box::new(ScriptedRng::new(vec![10, 10, 1])))
        .unwrap();
    assert!(battle.player().sprite.is_none());
    assert!(battle.enemy().sprite.is_none());
    let mut fb = FrameBuffer::new(RenderConfig::new(320, 240), Rgba::BLACK);
    battle.draw(&mut fb);
    assert!(distinct_colors(&fb) > 4);
}

fn build_wild_test_files() -> HashMap<String, Vec<u8>> {
    let mut files = HashMap::new();
    files.insert(
        ".dotzuki-editor.json".into(),
        serde_json::to_vec(&serde_json::json!({
            "name": "Wild & Learnset",
            "dataRoot": "./data",
            "activities": [
                { "id": "maps", "type": "map", "enabled": true, "config": { "mapsDir": "maps" } },
                { "id": "scripts", "type": "script", "enabled": true, "config": { "scriptsDir": "maps", "extension": ".scene" } },
                {
                    "id": "data",
                    "type": "data",
                    "enabled": true,
                    "config": {
                        "tables": [
                            { "id": "heroes", "dir": "heroes", "fields": ["name", "hp", "atk", "def", "spd", "mp", "skills", "learnset"] },
                            { "id": "monsters", "dir": "monsters", "fields": ["name", "hp", "atk", "def", "spd", "mp", "exp", "skills"] },
                            { "id": "spells", "dir": "spells", "fields": ["name", "type", "power", "mpCost"] },
                            { "id": "items", "dir": "items", "fields": ["name", "healHp", "equipSlot", "atkBonus", "defBonus", "effect"] }
                        ]
                    }
                }
            ],
            "game": { "entryMap": "Town" },
            "battle": {
                "party": { "table": "heroes" },
                "enemies": { "table": "monsters" },
                "skills": { "table": "spells" },
                "items": {
                    "table": "items",
                    "healField": "healHp",
                    "starting": { "iron_sword": 1, "bronze_sword": 1, "regen_ring": 1, "power_helm": 1, "potion": 2 }
                },
                "levels": {
                    "curve": { "base": 10, "exponent": 2 },
                    "growth": 0.10,
                    "maxLevel": 20
                },
                "resource": "mp",
                "rules": "data/rules.ron"
            }
        }))
        .unwrap(),
    );
    files.insert(
        "data/maps/Town/map.tmx.json".into(),
        simple_tmx(6, 6, None, false),
    );
    files.insert("data/maps/Town/tileset.png".into(), flat_tileset_png());
    files.insert(
        "data/maps/Town/script.scene".into(),
        br#"game_scene Town {
  @storyline("boot") {
    @trigger(map = "Town", on_enter = true)
    equipItem("aria", "iron_sword")
    equipItem("aria", "regen_ring")
    equipItem("aria", "power_helm")
    startWildBattle("slime", 5)
  }
}
"#
        .to_vec(),
    );
    files.insert(
        "data/rules.ron".into(),
        br#"Ruleset(
    stats: ["hp", "atk", "def", "spd"],
    types: [],
    resources: ["mp"],
    effects: [
        Effect(id: "regen-aura", kind: Item, hooks: [
            Hook(on: "Residual", do: [
                HealFraction(num: 1, den: 10, of: MaxHp, target: Target),
            ]),
        ]),
        Effect(id: "battle-focus", kind: Ability, hooks: [
            Hook(on: "SwitchIn", do: [
                Boost(stat: "atk", stages: 1, target: Source),
            ]),
        ]),
    ],
)"#
        .to_vec(),
    );
    files.insert(
        "data/heroes/aria.json".into(),
        br#"{
  "id": "aria",
  "name": "Aria",
  "hp": 100,
  "atk": 40,
  "def": 20,
  "spd": 30,
  "mp": 20,
  "skills": ["slash"],
  "learnset": [
    { "level": 2, "skill": "nova" }
  ]
}"#
        .to_vec(),
    );
    files.insert(
        "data/monsters/slime.json".into(),
        br#"{"id":"slime","name":"Slime","hp":30,"atk":10,"def":8,"spd":5,"mp":0,"exp":15,"skills":["slash"]}"#.to_vec(),
    );
    files.insert(
        "data/spells/slash.json".into(),
        br#"{"id":"slash","name":"Slash","type":"attack","power":50,"mpCost":0}"#.to_vec(),
    );
    files.insert(
        "data/spells/nova.json".into(),
        br#"{"id":"nova","name":"Star Nova","type":"attack","power":75,"mpCost":6}"#.to_vec(),
    );
    files.insert(
        "data/items/iron_sword.json".into(),
        br#"{"id":"iron_sword","name":"Iron Sword","equipSlot":"weapon","atkBonus":6,"effect":"ATK +6"}"#.to_vec(),
    );
    files.insert(
        "data/items/bronze_sword.json".into(),
        br#"{"id":"bronze_sword","name":"Bronze Sword","equipSlot":"weapon","atkBonus":4,"effect":"ATK +4"}"#.to_vec(),
    );
    files.insert(
        "data/items/regen_ring.json".into(),
        br#"{"id":"regen_ring","name":"Regen Ring","equipSlot":"accessory","defBonus":2,"effect":"regen-aura"}"#.to_vec(),
    );
    files.insert(
        "data/items/power_helm.json".into(),
        br#"{"id":"power_helm","name":"Power Helm","equipSlot":"head","defBonus":3,"effect":"battle-focus"}"#.to_vec(),
    );
    files.insert(
        "data/items/potion.json".into(),
        br#"{"id":"potion","name":"Potion","healHp":30}"#.to_vec(),
    );
    files
}

#[test]
fn wild_battle_level_override_equip_passives_and_learnset_level_up_e2e() {
    let project =
        LoadedProject::load_with_files(Arc::new(MemoryFiles::new(build_wild_test_files())))
            .unwrap();
    let mut game = RunnerGame::new(
        project,
        RunnerOptions {
            headless: true,
            rng_script: Some(vec![20, 12, 1]),
            ..RunnerOptions::default()
        },
    )
    .unwrap();

    let battle = game.battle().expect("wild battle started on boot");
    // 1. startWildBattle("slime", 5) overrode enemy level to 5 and grew HP: floor(30 * 1.40) == 42!
    assert_eq!(battle.enemy().level, 5);
    assert_eq!(battle.enemy().max_hp, 42);
    // 2. Equipment "effect": "ATK +6" did NOT pollute held_item, while BOTH
    //    `regen-aura` and `battle-focus` attached to passive_effects and
    //    `battle-focus` fired its SwitchIn hook (+1 ATK stage)!
    assert_eq!(battle.player().held_item, None);
    assert_eq!(
        battle.player().passive_effects,
        vec!["regen-aura".to_string(), "battle-focus".to_string()]
    );
    assert_eq!(battle.player().stages.attack, 1);

    // Dismiss SwitchIn intro narration ("Aria's Battle Focus!", "Aria's Attack rose!").
    while !game.battle().unwrap().in_menu() {
        press_btn(&mut game, GbButton::A);
    }
    // Fight -> Slash KOs the Lv5 Slime; Aria gains 15 EXP (>= 10), levels to 2, and learns Star Nova!
    press_btn(&mut game, GbButton::A); // Fight
    press_btn(&mut game, GbButton::A); // Slash
    let log = game.battle().unwrap().log().to_vec();
    assert!(
        log.iter().any(|l| l.contains("grew to level 2!")),
        "log: {log:?}"
    );
    assert!(
        log.iter().any(|l| l == "Aria learned Star Nova!"),
        "expected learnset unlock narration, got: {log:?}"
    );
    assert!(
        game.battle()
            .unwrap()
            .player()
            .skills
            .iter()
            .any(|s| s.id == "nova"),
        "Star Nova must be added to Aria's skills"
    );
    while game.battle().is_some() {
        press_btn(&mut game, GbButton::A);
    }

    // Open Start Menu -> Party: confirm Star Nova appears in Party details;
    // then open Bag -> Bronze Sword (atkBonus 4 vs equipped Iron Sword atkBonus 6) -> verify net delta `ATK-2`!
    press_btn(&mut game, GbButton::Start);
    press_btn(&mut game, GbButton::A); // Party
    let party_lines = game.menu_lines().unwrap();
    assert!(
        party_lines.iter().any(|l| l.contains("Star Nova")),
        "Party view must include learned skill: {party_lines:?}"
    );
    press_btn(&mut game, GbButton::B); // Back to Root
    press_btn(&mut game, GbButton::Down); // Bag
    press_btn(&mut game, GbButton::A);
    // Select `bronze_sword` (sorted first before `potion`).
    press_btn(&mut game, GbButton::A);
    let target_lines = game.menu_lines().unwrap();
    assert_eq!(
        target_lines,
        vec!["Aria ATK-2".to_string()],
        "equipment preview must display net delta against currently equipped weapon"
    );
}

// ── 3. Scrollable 4-Member Party Menu & Multi-Party Battle Item Target Picker ─

#[test]
fn scrollable_large_party_menu_and_battle_item_target_picker() {
    let mut files = build_wild_test_files();
    for (id, name) in [("bryn", "Bryn"), ("cora", "Cora"), ("dax", "Dax")] {
        files.insert(
            format!("data/heroes/{id}.json"),
            serde_json::to_vec(&serde_json::json!({
                "id": id,
                "name": name,
                "hp": 80,
                "atk": 15,
                "def": 12,
                "spd": 12,
                "mp": 15,
                "skills": ["slash"]
            }))
            .unwrap(),
        );
    }
    // Replace script so we start in overworld with Bryn injured, then trigger a battle.
    files.insert(
        "data/maps/Town/script.scene".into(),
        br#"game_scene Town {
  @storyline("fight_npc") {
    @trigger(map = "Town", coords = [3, 4])
    startBattle("slime")
  }
}
"#
        .to_vec(),
    );
    files.insert(
        "data/monsters/slime.json".into(),
        br#"{"id":"slime","name":"Slime","hp":200,"atk":10,"def":10,"spd":5,"mp":0,"exp":5,"skills":["slash"]}"#.to_vec(),
    );

    let project = LoadedProject::load_with_files(Arc::new(MemoryFiles::new(files))).unwrap();
    let mut game = RunnerGame::new(
        project,
        RunnerOptions {
            headless: true,
            rng_script: Some(vec![20, 10, 1]),
            ..RunnerOptions::default()
        },
    )
    .unwrap();

    // Open Start Menu -> Party with 4 heroes: verify scrolling down & rendering works cleanly.
    press_btn(&mut game, GbButton::Start);
    press_btn(&mut game, GbButton::A); // Party
    let lines = game.menu_lines().unwrap();
    assert!(
        lines.len() >= 16,
        "4 heroes produce >=16 detail lines: {}",
        lines.len()
    );
    let mut fb_top = FrameBuffer::new(RenderConfig::new(320, 240), Rgba::BLACK);
    game.draw(&mut fb_top);
    for _ in 0..4 {
        press_btn(&mut game, GbButton::Down);
    }
    let mut fb_scrolled = FrameBuffer::new(RenderConfig::new(320, 240), Rgba::BLACK);
    game.draw(&mut fb_scrolled);
    assert_ne!(
        fb_top.data, fb_scrolled.data,
        "scrolling 4-member Party view must shift rendered lines"
    );
    press_btn(&mut game, GbButton::B); // Root
    press_btn(&mut game, GbButton::B); // Close menu

    // Import save with Bryn injured (30/80 HP), then step onto coord trigger (3, 4) to enter battle!
    let mut save: serde_json::Value = serde_json::from_str(&game.export_save().unwrap()).unwrap();
    save["party"] = serde_json::json!([
        { "id": "aria", "hp": 100, "mp": 20 },
        { "id": "bryn", "hp": 30, "mp": 15 },
        { "id": "cora", "hp": 80, "mp": 15 },
        { "id": "dax", "hp": 80, "mp": 15 }
    ]);
    assert!(game.import_save(&save.to_string()));
    game.debug_place(3, 3, Direction::Down);
    for _ in 0..12 {
        if game.battle().is_some() {
            break;
        }
        step_frame(&mut game, GbButton::Down.bit_mask());
    }
    assert!(
        game.battle().is_some(),
        "stepping onto (3, 4) must fire coord trigger battle"
    );

    // Root -> Item (index 2) -> Potion -> opens multi-party target picker ("Use on whom?")
    // with cursor defaulted to injured ally Bryn (index 1)!
    press_btn(&mut game, GbButton::Down);
    press_btn(&mut game, GbButton::Down);
    press_btn(&mut game, GbButton::A); // Item menu
    press_btn(&mut game, GbButton::A); // Pick Potion -> opens ItemTarget!
    let target_items = game.battle().unwrap().menu_items();
    assert_eq!(target_items.len(), 4);
    assert!(
        target_items[1].contains("Bryn 30/80"),
        "targets: {target_items:?}"
    );
    assert_eq!(
        game.battle().unwrap().cursor(),
        1,
        "target picker auto-highlights injured ally Bryn"
    );
    press_btn(&mut game, GbButton::A); // Confirm target Bryn!
    assert!(
        game.battle()
            .unwrap()
            .log()
            .iter()
            .any(|l| l == "Bryn recovered 30 HP!"),
        "log: {:?}",
        game.battle().unwrap().log()
    );
    assert_eq!(game.battle().unwrap().party()[1].hp, 60);
}

// ── 4. Declarative Audio: Auto Map BGM, Battle/Victory/Resume, Loops & Vol ──

#[test]
fn declarative_audio_bgm_dedup_battle_victory_resume_loops_and_volumes() {
    let mut files = HashMap::new();
    files.insert(
        ".dotzuki-editor.json".into(),
        serde_json::to_vec(&serde_json::json!({
            "name": "Audio Hooks",
            "dataRoot": "./data",
            "activities": [
                { "id": "maps", "type": "map", "enabled": true, "config": { "mapsDir": "maps" } },
                { "id": "scripts", "type": "script", "enabled": true, "config": { "scriptsDir": "maps", "extension": ".scene" } },
                {
                    "id": "data",
                    "type": "data",
                    "enabled": true,
                    "config": {
                        "tables": [
                            { "id": "heroes", "dir": "heroes", "fields": ["name", "hp", "atk", "def", "spd", "skills"] },
                            { "id": "monsters", "dir": "monsters", "fields": ["name", "hp", "atk", "def", "spd", "skills"] },
                            { "id": "spells", "dir": "spells", "fields": ["name", "type", "power"] }
                        ]
                    }
                }
            ],
            "game": { "entryMap": "TownA" },
            "battle": {
                "party": { "table": "heroes" },
                "enemies": { "table": "monsters" },
                "skills": { "table": "spells" },
                "music": "battle_bgm",
                "victoryMusic": "victory_fanfare"
            }
        }))
        .unwrap(),
    );
    files.insert(
        "data/maps/TownA/map.tmx.json".into(),
        simple_tmx(6, 6, Some("town_bgm"), false),
    );
    files.insert("data/maps/TownA/tileset.png".into(), flat_tileset_png());
    files.insert(
        "data/maps/TownA/objects.json".into(),
        br#"{"warps":[{"x":4,"y":3,"dest_map":"TownB","dest_x":2,"dest_y":3}]}"#.to_vec(),
    );
    files.insert(
        "data/maps/TownB/map.tmx.json".into(),
        simple_tmx(6, 6, Some("town_bgm"), false),
    );
    files.insert("data/maps/TownB/tileset.png".into(), flat_tileset_png());
    files.insert(
        "data/maps/TownB/objects.json".into(),
        br#"{"warps":[{"x":4,"y":3,"dest_map":"Field","dest_x":2,"dest_y":3}]}"#.to_vec(),
    );
    files.insert(
        "data/maps/Field/map.tmx.json".into(),
        simple_tmx(6, 6, None, false),
    );
    files.insert("data/maps/Field/tileset.png".into(), flat_tileset_png());
    files.insert(
        "data/maps/Field/objects.json".into(),
        br#"{"music":"field_bgm"}"#.to_vec(),
    );
    files.insert(
        "data/maps/Field/script.scene".into(),
        br#"game_scene Field {
  @storyline("ambush") {
    @trigger(map = "Field", coords = [3, 3])
    setMusicVolume(0.4)
    setSfxVolume(0.7)
    startBattle("slime")
  }
}
"#
        .to_vec(),
    );
    files.insert(
        "data/heroes/aria.json".into(),
        br#"{"id":"aria","name":"Aria","hp":80,"atk":50,"def":10,"spd":20,"skills":["slash"]}"#
            .to_vec(),
    );
    files.insert(
        "data/monsters/slime.json".into(),
        br#"{"id":"slime","name":"Slime","hp":20,"atk":5,"def":5,"spd":5,"skills":["slash"]}"#
            .to_vec(),
    );
    files.insert(
        "data/spells/slash.json".into(),
        br#"{"id":"slash","name":"Slash","type":"attack","power":50}"#.to_vec(),
    );
    for (id, pitch, looping) in [
        ("town_bgm", 0, true),
        ("field_bgm", 4, true),
        ("battle_bgm", 7, true),
        ("victory_fanfare", 11, false),
    ] {
        files.insert(
            format!("data/audio/music/{id}.json"),
            chip_track(id, "music", pitch, looping),
        );
    }
    files.insert(
        "data/audio/sfx/hit.json".into(),
        chip_track("hit", "sfx", 2, false),
    );
    files.insert(
        "data/audio/loops.json".into(),
        br#"{"music/orch_town": 1.75}"#.to_vec(),
    );
    files.insert(
        "data/audio/music/boss.ogg.meta.json".into(),
        br#"{"loopStart": 3.5}"#.to_vec(),
    );

    let mem = Arc::new(MemoryFiles::new(files));
    let audio_probe = RunnerAudio::from_files(mem.as_ref(), "data", false);
    assert_eq!(audio_probe.loop_point("music/orch_town"), Some(1.75));
    assert_eq!(audio_probe.loop_point("music/boss"), Some(3.5));

    let project = LoadedProject::load_with_files(mem).unwrap();
    let mut game = RunnerGame::new(
        project,
        RunnerOptions {
            headless: true,
            pcm_audio: true,
            rng_script: Some(vec![10, 10, 1]),
            ..RunnerOptions::default()
        },
    )
    .unwrap();

    // Boot on TownA -> auto-plays `town_bgm`.
    assert_eq!(game.audio().current_music_id(), Some("town_bgm"));
    // Walk onto warp (4, 3) -> TownB shares `town_bgm` (deduped without restarting).
    game.debug_place(3, 3, Direction::Right);
    for _ in 0..32 {
        step_frame(&mut game, GbButton::Right.bit_mask());
    }
    assert_eq!(game.current_map_id(), Some("TownB"));
    assert_eq!(game.audio().current_music_id(), Some("town_bgm"));

    // Walk onto warp (4, 3) -> Field switches BGM to `field_bgm`.
    game.debug_place(3, 3, Direction::Right);
    for _ in 0..32 {
        step_frame(&mut game, GbButton::Right.bit_mask());
    }
    assert_eq!(game.current_map_id(), Some("Field"));
    assert_eq!(game.audio().current_music_id(), Some("field_bgm"));

    // Step onto (3, 3) in Field -> sets volumes + starts battle -> switches to `battle_bgm`!
    for _ in 0..10 {
        step_frame(&mut game, GbButton::Right.bit_mask());
    }
    assert!(game.battle().is_some());
    assert!((game.audio().bgm_volume() - 0.4).abs() < 1e-4);
    assert!((game.audio().sfx_volume() - 0.7).abs() < 1e-4);
    assert_eq!(game.audio().current_music_id(), Some("battle_bgm"));

    // Win the battle -> switches to `victory_fanfare` during victory narration!
    press_btn(&mut game, GbButton::A); // Fight
    press_btn(&mut game, GbButton::A); // Slash KOs Slime
    assert_eq!(game.audio().last_played_sfx(), Some("hit"));
    assert!(game.battle().unwrap().is_victory_narration());
    assert_eq!(game.audio().current_music_id(), Some("victory_fanfare"));

    // Dismiss victory narration -> battle ends and seamlessly resumes `field_bgm`!
    while game.battle().is_some() {
        press_btn(&mut game, GbButton::A);
    }
    assert_eq!(game.audio().current_music_id(), Some("field_bgm"));
}

// ── 5. Title Screen (New Game, 3-Slot Continue & Options) ───────────────────

#[test]
fn title_screen_new_game_options_and_three_slot_continue() {
    let tmp = TestDir::new("title-screen");
    let save_file = tmp.path().join(".dotzuki-save.json");
    let mut files = HashMap::new();
    files.insert(
        ".dotzuki-editor.json".into(),
        serde_json::to_vec(&serde_json::json!({
            "name": "Crystal Title",
            "dataRoot": "./data",
            "activities": [
                { "id": "maps", "type": "map", "enabled": true, "config": { "mapsDir": "maps" } }
            ],
            "game": {
                "entryMap": "Town",
                "titleScreen": true
            }
        }))
        .unwrap(),
    );
    files.insert(
        "data/maps/Town/map.tmx.json".into(),
        simple_tmx(6, 6, None, false),
    );
    files.insert("data/maps/Town/tileset.png".into(), flat_tileset_png());

    let mem: Arc<dyn dotzuki_runner::ProjectFiles> = Arc::new(MemoryFiles::new(files));
    let project = LoadedProject::load_with_files(Arc::clone(&mem)).unwrap();
    let mut game = RunnerGame::new(
        project,
        RunnerOptions {
            headless: true,
            save_file: Some(save_file.clone()),
            ..RunnerOptions::default()
        },
    )
    .unwrap();

    // No save exists yet -> ["New Game", "Options"].
    assert!(game.in_title_screen());
    assert_eq!(
        game.title_lines().unwrap(),
        vec!["New Game".to_string(), "Options".to_string()]
    );

    // Open Options -> lower BGM volume to 90%, switch language to zh, return to Root.
    press_btn(&mut game, GbButton::Down);
    press_btn(&mut game, GbButton::A); // Options
    press_btn(&mut game, GbButton::Left); // BGM 100% -> 90%
    assert!((game.audio().bgm_volume() - 0.9).abs() < 1e-4);
    press_btn(&mut game, GbButton::Down);
    press_btn(&mut game, GbButton::Down); // Language row
    press_btn(&mut game, GbButton::A); // Toggle en -> zh
    assert_eq!(game.lang(), "zh");
    press_btn(&mut game, GbButton::B); // Back to Root
    assert_eq!(
        game.title_lines().unwrap(),
        vec!["新游戏".to_string(), "设置".to_string()]
    );

    // Start New Game, move to (4, 4), and save into Slot 2 (index 1).
    press_btn(&mut game, GbButton::A);
    assert!(!game.in_title_screen());
    assert_eq!(game.current_map_id(), Some("Town"));
    game.debug_place(4, 4, Direction::Up);
    game.save_to_slot(1);

    // Reboot with the same save_file: Title Screen now offers ["New Game", "Continue", "Options"]!
    let project2 = LoadedProject::load_with_files(mem).unwrap();
    let mut game2 = RunnerGame::new(
        project2,
        RunnerOptions {
            headless: true,
            save_file: Some(save_file),
            ..RunnerOptions::default()
        },
    )
    .unwrap();
    assert!(game2.in_title_screen());
    assert_eq!(
        game2.title_lines().unwrap(),
        vec![
            "New Game".to_string(),
            "Continue".to_string(),
            "Options".to_string()
        ]
    );
    // Default cursor focuses Continue when saves exist -> confirm directly!
    press_btn(&mut game2, GbButton::A); // ContinueSlots
    let slot_rows = game2.title_lines().unwrap();
    assert_eq!(slot_rows.len(), 3);
    assert!(slot_rows[1].contains("2: Town"), "slots: {slot_rows:?}");
    press_btn(&mut game2, GbButton::A); // Load Slot 2
    assert!(!game2.in_title_screen());
    assert_eq!(game2.player_tile(), (4, 4));
}

// ── 6. Screen Size, Auto Walk Sheets, GUI Images, Tile Anim, Weather & Portraits ─

#[test]
fn custom_screen_walk_sheets_gui_images_tile_anim_weather_and_portraits() {
    let mut files = HashMap::new();
    files.insert(
        ".dotzuki-editor.json".into(),
        serde_json::to_vec(&serde_json::json!({
            "name": "Visual Capabilities",
            "dataRoot": "./data",
            "gfxRoot": "./gfx",
            "activities": [
                { "id": "maps", "type": "map", "enabled": true, "config": { "mapsDir": "maps" } },
                { "id": "scripts", "type": "script", "enabled": true, "config": { "scriptsDir": "maps", "extension": ".scene" } },
                { "id": "ui", "type": "ui", "enabled": true, "config": { "guiRoot": "assets/scenes" } }
            ],
            "game": {
                "entryMap": "Town",
                "scenesDir": "assets/scenes",
                "screenWidth": 384,
                "screenHeight": 216
            }
        }))
        .unwrap(),
    );
    files.insert(
        "data/maps/Town/map.tmx.json".into(),
        simple_tmx(12, 10, None, true),
    );
    files.insert("data/maps/Town/tileset.png".into(), flat_tileset_png());
    files.insert(
        "data/maps/Town/objects.json".into(),
        br#"{"npcs":[{"id":1,"name":"Giant","x":5,"y":5,"sprite":"overworld/giant.png"}]}"#
            .to_vec(),
    );
    // 48x64 player walk sheet (auto-detected 16x16 x 3x4) + 96x128 NPC walk sheet (auto-detected 32x32 x 3x4).
    files.insert(
        "gfx/overworld/player/sheet.png".into(),
        png_bytes(48, 64, |_x, _y| [0xE0, 0x40, 0x50, 0xFF]),
    );
    files.insert(
        "gfx/overworld/giant.png".into(),
        png_bytes(96, 128, |_x, _y| [0x40, 0x90, 0xF0, 0xC0]),
    );
    // Custom icon for .gui image(...) + portrait for @speaker(..., portrait = "aria").
    files.insert(
        "gfx/icons/badge.png".into(),
        png_bytes(16, 16, |_x, _y| [0xFF, 0xD8, 0x20, 0xFF]),
    );
    files.insert(
        "gfx/portraits/aria.png".into(),
        png_bytes(24, 24, |_x, _y| [0xF0, 0x60, 0x98, 0xFF]),
    );
    files.insert(
        "assets/scenes/hud.gui".into(),
        br#"screen BadgeHud {
  panel {
    rect = {tx: 0, ty: 0, tw: 10, th: 3}
    image("icons/badge") {
      rect = {tx: 1, ty: 1, tw: 2, th: 2}
    }
  }
}
"#
        .to_vec(),
    );
    files.insert(
        "data/maps/Town/script.scene".into(),
        br#"game_scene Town {
  @storyline("intro") {
    @trigger(map = "Town", on_enter = true)
    showScene("BadgeHud")
    setWeather("rain")
    setAmbientTint("night")
    @speaker("Aria", portrait = "aria") {
      "Stormy night in high resolution!"
    }
  }
}
"#
        .to_vec(),
    );

    let project = LoadedProject::load_with_files(Arc::new(MemoryFiles::new(files))).unwrap();
    let mut game = RunnerGame::new(
        project,
        RunnerOptions {
            headless: true,
            ..RunnerOptions::default()
        },
    )
    .unwrap();

    assert_eq!(game.screen_size(), (384, 216));
    assert_eq!(game.mounted_ui_names(), vec!["BadgeHud"]);
    assert_eq!(game.overworld_weather(), Some("rain"));
    assert!(game.ambient_tint().is_some());
    assert_eq!(game.active_portrait(), Some("aria"));

    // Verify run_headless produces a 384x216 framebuffer with the golden badge icon
    // blitted inside (8..24, 8..24) AND the pink portrait blitted inside the dialogue box!
    let mut fb0 = FrameBuffer::new(RenderConfig::new(384, 216), Rgba::BLACK);
    game.draw(&mut fb0);
    assert_eq!(
        fb0.get_pixel(12, 12),
        Some(Rgba::new(0xFF, 0xD8, 0x20, 0xFF)),
        ".gui image('icons/badge') must render golden PNG pixels via ImageRegistry"
    );
    assert_eq!(
        fb0.get_pixel(20, 216 - 48 + 16),
        Some(Rgba::new(0xF0, 0x60, 0x98, 0xFF)),
        "dialogue portrait must render beside text"
    );

    // Dismiss dialogue and advance 15 frames (~250ms > 200ms tile animation duration)
    // to confirm animated Tiled tile + rain particles update framebuffer pixels!
    dismiss_all_text(&mut game);
    let mut fb_a = FrameBuffer::new(RenderConfig::new(384, 216), Rgba::BLACK);
    game.draw(&mut fb_a);
    for _ in 0..15 {
        step_frame(&mut game, 0);
    }
    let mut fb_b = FrameBuffer::new(RenderConfig::new(384, 216), Rgba::BLACK);
    game.draw(&mut fb_b);
    assert_ne!(
        fb_a.data, fb_b.data,
        "tile animation + rain must animate across frames"
    );

    let headless_fb = run_headless(
        &mut game,
        &HeadlessOptions {
            frames: 4,
            press_a_every: 0,
            ..HeadlessOptions::default()
        },
    )
    .unwrap();
    assert_eq!((headless_fb.width(), headless_fb.height()), (384, 216));
}

// ── 7. Autonomous NPCs (Wander, Patrol, SightRange LOS) & Cross-Storyline Calls ─

#[test]
fn autonomous_npcs_sight_los_and_cross_storyline_subroutines() {
    let mut files = HashMap::new();
    files.insert(
        ".dotzuki-editor.json".into(),
        serde_json::to_vec(&serde_json::json!({
            "name": "NPC AI & Subroutines",
            "dataRoot": "./data",
            "activities": [
                { "id": "maps", "type": "map", "enabled": true, "config": { "mapsDir": "maps" } },
                { "id": "scripts", "type": "script", "enabled": true, "config": { "scriptsDir": "maps", "extension": ".scene" } }
            ],
            "game": { "entryMap": "Field" }
        }))
        .unwrap(),
    );
    files.insert(
        "data/maps/Field/map.tmx.json".into(),
        simple_tmx(12, 10, None, false),
    );
    files.insert("data/maps/Field/tileset.png".into(), flat_tileset_png());
    files.insert(
        "data/maps/Field/objects.json".into(),
        serde_json::to_vec(&serde_json::json!({
            "npcs": [
                {
                    "id": 1,
                    "name": "Wanderer",
                    "x": 2,
                    "y": 2,
                    "movement": "wander",
                    "radius": 1,
                    "moveInterval": 12
                },
                {
                    "id": 2,
                    "name": "Guard",
                    "x": 8,
                    "y": 2,
                    "facing": "down",
                    "sightRange": 4,
                    "sightFlag": "SPOTTED_BY_GUARD",
                    "talk": "guard_challenge"
                }
            ]
        }))
        .unwrap(),
    );
    files.insert(
        "data/maps/Field/helpers.scene".into(),
        br#"game_scene Helpers {
  @storyline("grant_badge") {
    setFlag("HELPER_CALLED")
    setVar("rankTitle", "Ranger")
  }
}
"#
        .to_vec(),
    );
    files.insert(
        "data/maps/Field/script.scene".into(),
        br#"@import "helpers.scene"

game_scene Field {
  @storyline("local_sub") {
    setFlag("LOCAL_SUB_CALLED")
  }

  @storyline("guard_challenge") {
    @trigger(map = "Field", npc = "Guard")
    grant_badge()
    local_sub()
    @speaker("Guard") {
      "Spotted you, {rankTitle}!"
    }
  }
}
"#
        .to_vec(),
    );

    let project = LoadedProject::load_with_files(Arc::new(MemoryFiles::new(files))).unwrap();
    let mut game = RunnerGame::new(
        project,
        RunnerOptions {
            headless: true,
            ..RunnerOptions::default()
        },
    )
    .unwrap();

    // Place player safely away at (2, 7) and run 40 idle frames so Wanderer at (2, 2) wanders!
    game.debug_place(2, 7, Direction::Down);
    let mut fb_before = FrameBuffer::new(RenderConfig::new(320, 240), Rgba::BLACK);
    game.draw(&mut fb_before);
    for _ in 0..40 {
        step_frame(&mut game, 0);
    }
    let mut fb_after = FrameBuffer::new(RenderConfig::new(320, 240), Rgba::BLACK);
    game.draw(&mut fb_after);
    assert_ne!(
        fb_before.data, fb_after.data,
        "wandering NPC must autonomously step within its radius"
    );

    // Place player at (8, 5) — 3 tiles straight ahead of Guard at (8, 2) facing Down (sightRange 4)!
    game.debug_place(8, 5, Direction::Left);
    step_frame(&mut game, 0);
    assert!(
        game.flag("SPOTTED_BY_GUARD"),
        "entering Guard's sightRange must immediately set sightFlag"
    );

    // Advance frames for the "!" alert bubble + 2-tile walk-up approach -> runs `guard_challenge`!
    for _ in 0..80 {
        if game.dialogue_text().is_some() {
            break;
        }
        step_frame(&mut game, 0);
    }
    assert!(
        game.flag("HELPER_CALLED"),
        "imported storyline subroutine must run"
    );
    assert!(
        game.flag("LOCAL_SUB_CALLED"),
        "local storyline subroutine must run"
    );
    assert_eq!(
        game.dialogue_text(),
        Some("Guard: Spotted you, Ranger!"),
        "{{rankTitle}} persistent variable fallback must interpolate cleanly"
    );
}

// ── 8. Flagship `examples/vertical-slice` End-to-End Playthrough & Screenshots ─

#[test]
fn flagship_vertical_slice_end_to_end_playthrough_and_screenshots() {
    let vs_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/vertical-slice");
    let tmp = TestDir::new("vs-playthrough");
    let save_path = tmp.path().join(".dotzuki-save.json");

    let project = LoadedProject::load(&vs_root).expect("load examples/vertical-slice");
    let mut game = RunnerGame::new(
        project,
        RunnerOptions {
            headless: true,
            pcm_audio: true,
            save_file: Some(save_path),
            rng_script: Some(vec![10, 12, 1]),
            ..RunnerOptions::default()
        },
    )
    .unwrap();

    let shot_dir = std::env::var("DOTZUKI_TEST_SCREENSHOT_DIR")
        .ok()
        .map(PathBuf::from)
        .unwrap_or_else(|| tmp.path().to_path_buf());
    fs::create_dir_all(&shot_dir).unwrap();

    // 1. Boots onto Title Screen with `hometown` BGM playing; screenshot #1 is non-uniform.
    assert!(game.in_title_screen());
    assert_eq!(game.audio().current_music_id(), Some("hometown"));
    let title_shot = shot_dir.join("01_title.png");
    let fb_title = run_headless(
        &mut game,
        &HeadlessOptions {
            frames: 2,
            press_a_every: 0,
            screenshot: Some(title_shot.clone()),
            ..HeadlessOptions::default()
        },
    )
    .unwrap();
    assert!(title_shot.is_file());
    assert!(
        distinct_colors(&fb_title) > 12,
        "title screen must render rich backdrop + UI"
    );

    // 2. Press A on "New Game" -> enters Hometown, triggers `hometown_intro` ONCE,
    //    mounts `QuestHud` with icon, and shows `guide` dialogue portrait!
    press_btn(&mut game, GbButton::A);
    assert!(!game.in_title_screen());
    assert_eq!(game.current_map_id(), Some("Hometown"));
    assert!(game.flag("HOMETOWN_INTRO_DONE"));
    assert_eq!(game.mounted_ui_names(), vec!["QuestHud"]);

    // Advance past the player's "!" emotion cutscene into Guide's portrait dialogue.
    for _ in 0..35 {
        if game.dialogue_text().is_some() {
            break;
        }
        step_frame(&mut game, 0);
    }
    assert_eq!(game.active_portrait(), Some("guide"));
    let dialog_shot = shot_dir.join("02_dialogue_portrait.png");
    let fb_dialog = run_headless(
        &mut game,
        &HeadlessOptions {
            frames: 1,
            press_a_every: 0,
            screenshot: Some(dialog_shot.clone()),
            ..HeadlessOptions::default()
        },
    )
    .unwrap();
    assert!(dialog_shot.is_file());
    assert!(distinct_colors(&fb_dialog) > 16);

    dismiss_all_text(&mut game);
    // QuestHud stays persistently visible after intro!
    assert_eq!(game.mounted_ui_names(), vec!["QuestHud"]);

    // 3. Step onto Hometown waystone coord trigger (15, 7) -> receives `moon_charm`!
    game.debug_place(14, 7, Direction::Right);
    for _ in 0..12 {
        step_frame(&mut game, GbButton::Right.bit_mask());
    }
    assert!(game.flag("TOUCHED_VILLAGE_RUNE"));
    assert_eq!(game.active_portrait(), Some("aria"));
    dismiss_all_text(&mut game);
    assert_eq!(
        game.inventory().and_then(|i| i.get("moon_charm")).copied(),
        Some(1)
    );

    // 4. Talk to Guide at (11, 6) -> Recruit Bryn + test `shared_inn()` cross-storyline call!
    game.debug_place(11, 7, Direction::Up);
    press_btn(&mut game, GbButton::A); // Talk to Guide
    dismiss_all_text(&mut game);
    //Wait: dismiss_all_text would pick option 0 ("Recruit Bryn") on ShowChoice!
    assert!(
        game.party_state().unwrap().iter().any(|m| m.id == "bryn"),
        "option 0 recruits Bryn into the party"
    );

    // 5. Warp east (18, 7) to Clearing -> BGM switches to `clearing`, `clearing_enter` plays once.
    game.debug_place(17, 7, Direction::Right);
    for _ in 0..35 {
        step_frame(&mut game, GbButton::Right.bit_mask());
    }
    assert_eq!(game.current_map_id(), Some("Clearing"));
    assert_eq!(game.audio().current_music_id(), Some("clearing"));
    dismiss_all_text(&mut game);

    // 6. Step onto (6, 5) into Scout Kai's sightRange -> LOS approach + Rival trainer battle!
    game.debug_place(6, 5, Direction::Right);
    step_frame(&mut game, 0);
    assert!(game.flag("SCOUT_CHALLENGED"));
    for _ in 0..90 {
        if game.dialogue_text().is_some() {
            break;
        }
        step_frame(&mut game, 0);
    }
    assert_eq!(game.active_portrait(), Some("scout"));
    dismiss_all_text(&mut game);
    assert!(
        game.battle().is_some(),
        "Scout encounter starts rival battle"
    );
    assert_eq!(game.audio().current_music_id(), Some("battle"));
    assert!(game.battle().unwrap().player().sprite.is_some());
    assert!(game.battle().unwrap().enemy().sprite.is_some());

    let battle_shot = shot_dir.join("03_battle_sprites.png");
    let fb_battle = run_headless(
        &mut game,
        &HeadlessOptions {
            frames: 20,
            press_a_every: 0,
            screenshot: Some(battle_shot.clone()),
            ..HeadlessOptions::default()
        },
    )
    .unwrap();
    assert!(battle_shot.is_file());
    assert!(distinct_colors(&fb_battle) > 16);

    // Defeat Rival's Goblin -> Aria levels up to Lv 2 and learns Guard Stance,
    // victory fanfare plays, and Clearing BGM resumes afterward!
    for _ in 0..30 {
        if game.battle().is_none() {
            break;
        }
        press_btn(&mut game, GbButton::A);
    }
    assert!(game.battle().is_none());
    assert_eq!(game.audio().current_music_id(), Some("clearing"));
    dismiss_all_text(&mut game);
    assert!(game.flag("SCOUT_DEFEATED"));
    assert_eq!(game.party_state().unwrap()[0].level, 2);
}

#[test]
fn readonly_bundle_save_path_falls_back_to_user_data_dir() {
    let tmp = TestDir::new("readonly-bundle");
    let writable_dir = tmp.path().join("writable");
    fs::create_dir_all(&writable_dir).unwrap();
    assert_eq!(
        dotzuki_runner::save::resolve_bundle_save_path(&writable_dir, "Moonvale Vertical Slice"),
        writable_dir.join(".dotzuki-save.json")
    );

    // Unwritable / read-only bundle directory must fall back to OS user data dir
    // (`.../dotzuki/moonvale-vertical-slice/.dotzuki-save.json`) instead of crashing!
    let ro_dir = tmp.path().join("readonly");
    fs::create_dir_all(&ro_dir).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&ro_dir, fs::Permissions::from_mode(0o555)).unwrap();
        let resolved =
            dotzuki_runner::save::resolve_bundle_save_path(&ro_dir, "Moonvale Vertical Slice");
        fs::set_permissions(&ro_dir, fs::Permissions::from_mode(0o755)).unwrap();
        if resolved != ro_dir.join(".dotzuki-save.json") {
            let s = resolved.to_string_lossy();
            assert!(
                s.contains("dotzuki") && s.contains("moonvale-vertical-slice"),
                "expected fallback under dotzuki/moonvale-vertical-slice, got {s}"
            );
        }
    }
    let missing_ro = tmp.path().join("nonexistent_mount").join("bundle");
    let fallback =
        dotzuki_runner::save::resolve_bundle_save_path(&missing_ro, "Moonvale Vertical Slice");
    let fb_str = fallback.to_string_lossy();
    assert!(
        fb_str.contains("dotzuki") && fb_str.contains("moonvale-vertical-slice"),
        "expected user-data fallback path, got {fb_str}"
    );
    // Distinct ASCII titles that normalize to the same words must resolve to distinct fallback save paths!
    let fb_space = dotzuki_runner::save::resolve_bundle_save_path(&missing_ro, "Moon Vale");
    let fb_dash = dotzuki_runner::save::resolve_bundle_save_path(&missing_ro, "Moon-Vale");
    assert_ne!(
        fb_space, fb_dash,
        "Moon Vale and Moon-Vale must not collide on the same fallback save directory"
    );
}

fn distinct_colors(fb: &FrameBuffer) -> usize {
    use std::collections::HashSet;
    fb.data
        .chunks_exact(4)
        .map(|p| (p[0], p[1], p[2]))
        .collect::<HashSet<_>>()
        .len()
}

#[test]
fn review_regressions_narrow_title_utf8_tint_weather_reset_save_safety_and_external_saves() {
    let tmp = TestDir::new("review-regressions");
    let save_file = tmp.path().join(".dotzuki-save.json");
    let mut files = HashMap::new();
    files.insert(
        ".dotzuki-editor.json".into(),
        serde_json::to_vec(&serde_json::json!({
            "name": "Narrow Title & Weather Test",
            "dataRoot": "./data",
            "activities": [
                { "id": "maps", "type": "map", "enabled": true, "config": { "mapsDir": "maps" } },
                { "id": "scripts", "type": "script", "enabled": true, "config": { "scriptsDir": "maps" } }
            ],
            "game": {
                "entryMap": "RainTown",
                "titleScreen": true,
                "screenWidth": 128,
                "screenHeight": 96
            },
            "shop": { "currency": "G", "startMoney": 100 }
        }))
        .unwrap(),
    );
    files.insert(
        "data/maps/RainTown/map.tmx.json".into(),
        simple_tmx(6, 6, None, false),
    );
    files.insert("data/maps/RainTown/tileset.png".into(), flat_tileset_png());
    files.insert(
        "data/maps/RainTown/objects.json".into(),
        serde_json::to_vec(&serde_json::json!({
            "weather": "rain",
            "ambientTint": "night",
            "npcs": [
                { "id": 1, "name": "Tester", "x": 3, "y": 2, "facing": "down", "talk": "bad_tint" }
            ],
            "warps": [
                { "x": 4, "y": 3, "dest_map": "SunnyField", "dest_x": 2, "dest_y": 2 }
            ],
            "signs": []
        }))
        .unwrap(),
    );
    files.insert(
        "data/maps/RainTown/script.scene".into(),
        r#"
game_scene RainTown {
    @storyline("bad_tint") {
        @trigger(map = "RainTown", npc = 1)
        setAmbientTint("夜晚")
        setFlag("KEPT_PROGRESS")
    }
}
"#
        .as_bytes()
        .to_vec(),
    );
    files.insert(
        "data/maps/SunnyField/map.tmx.json".into(),
        simple_tmx(6, 6, None, false),
    );
    files.insert(
        "data/maps/SunnyField/tileset.png".into(),
        flat_tileset_png(),
    );

    // 1. Pre-populate Slot 0 so we also test New Game choosing empty Slot 1!
    let existing_slot0 = dotzuki_runner::GameSave {
        version: dotzuki_runner::save::SAVE_VERSION,
        map: Some("SunnyField".into()),
        player: dotzuki_runner::save::PlayerSave {
            x: 1,
            y: 1,
            facing: "down".into(),
            level: 0,
        },
        heal_point: None,
        flags: HashMap::from([("SLOT0_SENTINEL".into(), true)]),
        lang: Some("en".into()),
        party: None,
        inventory: None,
        money: Some(777),
        party_roster: None,
        object_states: HashMap::new(),
        vars: HashMap::new(),
        mounted_ui: Vec::new(),
        completed_storylines: Default::default(),
        play_time_secs: 42,
        scripted_weather: None,
        scripted_ambient_tint: None,
        active_weather: None,
        active_ambient_tint: None,
        npc_states: Vec::new(),
    };
    existing_slot0.write_slot(&save_file, 0).unwrap();

    // Also write a broken save in Slot 2 pointing to a deleted map!
    let broken_slot2 = dotzuki_runner::GameSave {
        map: Some("DeletedDungeon".into()),
        ..existing_slot0.clone()
    };
    broken_slot2.write_slot(&save_file, 2).unwrap();

    let mem: Arc<dyn dotzuki_runner::ProjectFiles> = Arc::new(MemoryFiles::new(files));
    let project = LoadedProject::load_with_files(Arc::clone(&mem)).unwrap();
    let mut game = RunnerGame::new(
        project,
        RunnerOptions {
            headless: true,
            write_saves: true,
            save_file: Some(save_file.clone()),
            ..RunnerOptions::default()
        },
    )
    .unwrap();

    // #4: Drawing Title Screen at 128×96 must NOT panic on clamp!
    assert_eq!(game.screen_size(), (128, 96));
    let mut fb = FrameBuffer::new(
        dotzuki_engine::render_config::RenderConfig::new(128, 96),
        Rgba::BLACK,
    );
    game.draw(&mut fb);

    // #3: Because Slot 0 exists, cursor defaulted to `Continue` (index 1).
    // Move Up to `New Game` (index 0) and confirm: it must pick empty Slot 1
    // instead of overwriting Slot 0!
    press_btn(&mut game, GbButton::Up);
    press_btn(&mut game, GbButton::A);
    assert!(!game.in_title_screen());
    assert_eq!(game.active_save_slot(), 1);
    assert_eq!(game.overworld_weather(), Some("rain"));
    assert!(game.ambient_tint().is_some());

    // #13: Trigger `setAmbientTint("夜晚")` (6 UTF-8 bytes, 2 CJK chars) -> no panic!
    game.debug_place(3, 3, Direction::Up);
    press_btn(&mut game, GbButton::A);
    assert_eq!(game.snapshot_save().flags.get("KEPT_PROGRESS"), Some(&true));
    // Slot 0 save on disk is still intact after autosave!
    let slot0_after = dotzuki_runner::GameSave::load_slot(&save_file, 0).unwrap();
    assert_eq!(slot0_after.flags.get("SLOT0_SENTINEL"), Some(&true));
    assert_eq!(slot0_after.money, Some(777));

    // #2: Loading broken Slot 2 (`DeletedDungeon`) must return false AND keep
    // current flags, active_save_slot (1), and current map (`RainTown`) intact!
    assert!(!game.load_from_slot(2));
    assert_eq!(game.active_save_slot(), 1);
    assert_eq!(game.current_map_id(), Some("RainTown"));
    assert_eq!(game.snapshot_save().flags.get("KEPT_PROGRESS"), Some(&true));

    // #12: Warp from `RainTown` (rain + night tint) onto `SunnyField` (no weather/tint)
    // -> map-default weather and ambient tint reset cleanly!
    game.debug_place(3, 3, Direction::Right);
    for _ in 0..45 {
        let mut step_in = InputState::new();
        step_in.set_from_bitmask(GbButton::Right.bit_mask());
        game.update(&step_in);
    }
    assert_eq!(game.current_map_id(), Some("SunnyField"));
    assert_eq!(game.overworld_weather(), None);
    assert_eq!(game.ambient_tint(), None);

    // #3b: Now occupy all 3 slots and reboot Title Screen -> selecting New Game
    // must require explicit slot selection + ConfirmOverwrite (default Cancel)!
    existing_slot0.write_slot(&save_file, 2).unwrap();
    let project2 = LoadedProject::load_with_files(Arc::clone(&mem)).unwrap();
    let mut game2 = RunnerGame::new(
        project2,
        RunnerOptions {
            headless: true,
            write_saves: true,
            save_file: Some(save_file),
            ..RunnerOptions::default()
        },
    )
    .unwrap();
    press_btn(&mut game2, GbButton::Up); // Move from Continue (1) -> New Game (0)
    press_btn(&mut game2, GbButton::A); // All slots full -> opens NewGameOverwriteSlots!
    assert!(game2.in_title_screen());
    assert_eq!(game2.title_lines().unwrap().len(), 3);
    press_btn(&mut game2, GbButton::Down); // Highlight Slot 2 (index 1)
    press_btn(&mut game2, GbButton::A); // Opens ConfirmOverwrite { slot: 1 } (cursor 0 = Cancel)
    assert_eq!(
        game2.title_lines().unwrap(),
        vec!["Cancel".to_string(), "Overwrite Slot 2".to_string()]
    );
    press_btn(&mut game2, GbButton::A); // Pressing A on default Cancel goes back!
    assert!(game2.in_title_screen());
    press_btn(&mut game2, GbButton::A); // Re-open ConfirmOverwrite { slot: 1 }
    press_btn(&mut game2, GbButton::Down); // Move to "Overwrite Slot 2"
    press_btn(&mut game2, GbButton::A); // Confirm overwrite!
    assert!(!game2.in_title_screen());
    assert_eq!(game2.active_save_slot(), 1);

    // #6: Non-touch `external_saves: true` host (keyboard WASM) must hide the
    // 3-slot disk picker in the Start menu and show the player-managed note!
    let project3 = LoadedProject::load_with_files(mem).unwrap();
    let mut wasm_like = RunnerGame::new(
        project3,
        RunnerOptions {
            map: Some("SunnyField".into()),
            headless: true,
            external_saves: true,
            ..RunnerOptions::default()
        },
    )
    .unwrap();
    press_btn(&mut wasm_like, GbButton::Start);
    press_btn(&mut wasm_like, GbButton::Down);
    press_btn(&mut wasm_like, GbButton::Down); // Save
    press_btn(&mut wasm_like, GbButton::A);
    // Pressing A once dismisses the "The player manages your save." note back to Root
    // rather than saving into a fake disk slot!
    press_btn(&mut wasm_like, GbButton::B);
    press_btn(&mut wasm_like, GbButton::B);
    assert_eq!(wasm_like.current_map_id(), Some("SunnyField"));
}

#[test]
fn round3_npc_reservation_dialogue_only_continue_and_compact_battle_hud() {
    // 1. Two opposing patrol NPCs targeting the same empty middle tile (2, 2)
    //    on the exact same movement interval must NEVER collide onto (2, 2)!
    let mut patrol_files = HashMap::new();
    patrol_files.insert(
        ".dotzuki-editor.json".into(),
        serde_json::to_vec(&serde_json::json!({
            "name": "Patrol Collision Guard",
            "dataRoot": "./data",
            "activities": [
                { "id": "maps", "type": "map", "enabled": true, "config": { "mapsDir": "maps" } }
            ],
            "game": { "entryMap": "Arena" }
        }))
        .unwrap(),
    );
    patrol_files.insert(
        "data/maps/Arena/map.tmx.json".into(),
        simple_tmx(6, 6, None, false),
    );
    patrol_files.insert("data/maps/Arena/tileset.png".into(), flat_tileset_png());
    patrol_files.insert(
        "data/maps/Arena/objects.json".into(),
        serde_json::to_vec(&serde_json::json!({
            "npcs": [
                {
                    "id": 1,
                    "name": "LeftGuard",
                    "x": 1,
                    "y": 2,
                    "facing": "right",
                    "movement": "patrol",
                    "moveInterval": 12,
                    "patrol": [[2, 2], [1, 2]]
                },
                {
                    "id": 2,
                    "name": "RightGuard",
                    "x": 3,
                    "y": 2,
                    "facing": "left",
                    "movement": "patrol",
                    "moveInterval": 12,
                    "patrol": [[2, 2], [3, 2]]
                }
            ]
        }))
        .unwrap(),
    );
    let patrol_proj =
        LoadedProject::load_with_files(Arc::new(MemoryFiles::new(patrol_files))).unwrap();
    let mut patrol_game = RunnerGame::new(
        patrol_proj,
        RunnerOptions {
            headless: true,
            ..RunnerOptions::default()
        },
    )
    .unwrap();
    patrol_game.debug_place(1, 4, Direction::Down);
    for tick in 0..90 {
        step_frame(&mut patrol_game, 0);
        let t0 = patrol_game.npc_tile(0).unwrap();
        let t1 = patrol_game.npc_tile(1).unwrap();
        assert_ne!(
            t0, t1,
            "tick {tick}: autonomous patrol NPCs must never share destination tile {t0:?}"
        );
    }

    // 2. Dialogue-only project with `titleScreen: true`: finishing `main`
    //    autosaves; selecting `Continue` on a reboot restores flags AND
    //    re-enters `main` rather than stranding the player on `Mode::Idle`.
    let tmp = TestDir::new("dialogue-only-continue");
    let save_file = tmp.path().join(".dotzuki-save.json");
    let mut vn_files = HashMap::new();
    vn_files.insert(
        ".dotzuki-editor.json".into(),
        serde_json::to_vec(&serde_json::json!({
            "name": "月见视觉小说",
            "dataRoot": "./data",
            "activities": [
                { "id": "scripts", "type": "script", "enabled": true, "config": { "scriptsDir": "scenes", "extension": ".scene" } }
            ],
            "game": {
                "titleScreen": true
            }
        }))
        .unwrap(),
    );
    vn_files.insert(
        "data/scenes/Main.scene".into(),
        br#"game_scene Main {
  @storyline("main") {
    @if (getFlag("PLAYED_ONCE")) {
      @speaker("Narrator") { "Welcome back to Chapter 2!" }
    } @else {
      setFlag("PLAYED_ONCE")
      @speaker("Narrator") { "Prologue complete!" }
    }
  }
}
"#
        .to_vec(),
    );
    let vn_mem: Arc<dyn dotzuki_runner::ProjectFiles> = Arc::new(MemoryFiles::new(vn_files));
    let vn_proj1 = LoadedProject::load_with_files(Arc::clone(&vn_mem)).unwrap();
    let mut vn_game1 = RunnerGame::new(
        vn_proj1,
        RunnerOptions {
            headless: true,
            write_saves: true,
            save_file: Some(save_file.clone()),
            ..RunnerOptions::default()
        },
    )
    .unwrap();
    assert!(vn_game1.in_title_screen());
    press_btn(&mut vn_game1, GbButton::A); // New Game -> runs `main`
    assert!(
        vn_game1
            .dialogue_text()
            .is_some_and(|t| t.contains("Prologue complete!")),
        "got: {:?}",
        vn_game1.dialogue_text()
    );
    press_btn(&mut vn_game1, GbButton::A); // Finish `main` -> autosaves PLAYED_ONCE
    assert!(vn_game1.dialogue_text().is_none());

    let vn_proj2 = LoadedProject::load_with_files(vn_mem).unwrap();
    let mut vn_game2 = RunnerGame::new(
        vn_proj2,
        RunnerOptions {
            headless: true,
            write_saves: true,
            save_file: Some(save_file),
            ..RunnerOptions::default()
        },
    )
    .unwrap();
    assert!(vn_game2.in_title_screen());
    // Default cursor is `Continue` (index 1); press A -> ContinueSlots -> press A on Slot 1!
    press_btn(&mut vn_game2, GbButton::A);
    press_btn(&mut vn_game2, GbButton::A);
    assert!(!vn_game2.in_title_screen());
    assert!(
        vn_game2
            .dialogue_text()
            .is_some_and(|t| t.contains("Welcome back to Chapter 2!")),
        "Continue on dialogue-only project must restore flags and launch entry scene `main`, got: {:?}",
        vn_game2.dialogue_text()
    );

    // 3. Compact battle HUD (`160×144` and `128×96`): must draw enemy + player
    //    panels cleanly within small logical viewports without overlap/overflow.
    for (w, h) in [(160u32, 144u32), (128u32, 96u32)] {
        let mut bfiles = build_wild_test_files();
        let mut manifest: serde_json::Value =
            serde_json::from_slice(&bfiles[".dotzuki-editor.json"]).unwrap();
        manifest["game"]["screenWidth"] = serde_json::json!(w);
        manifest["game"]["screenHeight"] = serde_json::json!(h);
        bfiles.insert(
            ".dotzuki-editor.json".into(),
            serde_json::to_vec(&manifest).unwrap(),
        );
        let bproj = LoadedProject::load_with_files(Arc::new(MemoryFiles::new(bfiles))).unwrap();
        let mut bgame = RunnerGame::new(
            bproj,
            RunnerOptions {
                headless: true,
                rng_script: Some(vec![20, 12, 1]),
                ..RunnerOptions::default()
            },
        )
        .unwrap();
        assert_eq!(bgame.screen_size(), (w, h));
        while !bgame.battle().unwrap().in_menu() {
            press_btn(&mut bgame, GbButton::A);
        }
        let mut fb = FrameBuffer::new(RenderConfig::new(w, h), Rgba::BLACK);
        bgame.draw(&mut fb);
        let non_black = fb
            .data
            .chunks_exact(4)
            .filter(|px| px[0] != 0 || px[1] != 0 || px[2] != 0)
            .count();
        assert!(
            non_black > 200,
            "compact {w}x{h} battle HUD should render visible panels, got {non_black} non-black px"
        );
    }

    // 4. `RunnerOptions { fresh: true }` on a project with `titleScreen: true`:
    //    suppresses `Continue` (rows = ["New Game", "Options"], cursor = 0)
    //    even when Slot 0 is occupied on disk, while still routing `New Game`
    //    to empty Slot 1 (or overwrite confirmation if all 3 slots are full)!
    let fresh_tmp = TestDir::new("fresh-title");
    let fresh_save_path = fresh_tmp.path().join(".dotzuki-save.json");
    let mut fresh_files = HashMap::new();
    fresh_files.insert(
        ".dotzuki-editor.json".into(),
        serde_json::to_vec(&serde_json::json!({
            "name": "Fresh Title Check",
            "dataRoot": "./data",
            "activities": [
                { "id": "maps", "type": "map", "enabled": true, "config": { "mapsDir": "maps" } }
            ],
            "game": { "entryMap": "Town", "titleScreen": true }
        }))
        .unwrap(),
    );
    fresh_files.insert(
        "data/maps/Town/map.tmx.json".into(),
        simple_tmx(6, 6, None, false),
    );
    fresh_files.insert("data/maps/Town/tileset.png".into(), flat_tileset_png());

    let slot0 = dotzuki_runner::GameSave {
        version: dotzuki_runner::save::SAVE_VERSION,
        map: Some("Town".into()),
        player: dotzuki_runner::save::PlayerSave {
            x: 2,
            y: 2,
            facing: "down".into(),
            level: 0,
        },
        heal_point: None,
        flags: HashMap::from([("OLD_SAVE".into(), true)]),
        lang: Some("en".into()),
        party: None,
        inventory: None,
        money: Some(500),
        party_roster: None,
        object_states: HashMap::new(),
        vars: HashMap::new(),
        mounted_ui: Vec::new(),
        completed_storylines: Default::default(),
        play_time_secs: 99,
        scripted_weather: None,
        scripted_ambient_tint: None,
        active_weather: None,
        active_ambient_tint: None,
        npc_states: Vec::new(),
    };
    slot0.write_slot(&fresh_save_path, 0).unwrap();

    let fresh_proj =
        LoadedProject::load_with_files(Arc::new(MemoryFiles::new(fresh_files))).unwrap();
    let mut fresh_game = RunnerGame::new(
        fresh_proj,
        RunnerOptions {
            headless: true,
            fresh: true,
            write_saves: true,
            save_file: Some(fresh_save_path.clone()),
            ..RunnerOptions::default()
        },
    )
    .unwrap();
    assert!(fresh_game.in_title_screen());
    assert_eq!(
        fresh_game.title_lines().unwrap(),
        vec!["New Game".to_string(), "Options".to_string()],
        "--fresh must suppress Continue on Title Screen"
    );
    // Touch/A-confirm on Options BGM & SFX rows cycles volume (100% -> 0% -> 20% ...)
    press_btn(&mut fresh_game, GbButton::Down); // Options
    press_btn(&mut fresh_game, GbButton::A); // Enter Options (cursor 0 = BGM Volume)
    press_btn(&mut fresh_game, GbButton::A); // 100% -> 0%
    assert!((fresh_game.audio().bgm_volume() - 0.0).abs() < 1e-4);
    press_btn(&mut fresh_game, GbButton::A); // 0% -> 20%
    assert!((fresh_game.audio().bgm_volume() - 0.2).abs() < 1e-4);
    press_btn(&mut fresh_game, GbButton::Down); // SFX Volume (row 1)
    press_btn(&mut fresh_game, GbButton::A); // 100% -> 0%
    assert!((fresh_game.audio().sfx_volume() - 0.0).abs() < 1e-4);
    press_btn(&mut fresh_game, GbButton::B); // Back to Root (cursor = 0 = New Game)

    // Blindly pressing A starts New Game (in empty Slot 1, protecting Slot 0!)
    press_btn(&mut fresh_game, GbButton::A);
    assert!(!fresh_game.in_title_screen());
    assert!(!fresh_game.flag("OLD_SAVE"));
    assert_eq!(fresh_game.active_save_slot(), 1);

    // 5. Canonical 24×32 walk-sheet auto-detection preserves 5-col (120×128) and
    //    4-col (96×128) cell boundaries, `import_save` replaces deleted flags,
    //    and `heal_party_to_full` includes equipment HP/MP bonuses!
    let mut sheet_files = build_wild_test_files();
    sheet_files.insert(
        "data/items/life_charm.json".into(),
        br#"{"id":"life_charm","name":"Life Charm","equipSlot":"accessory","hpBonus":25,"mpBonus":10}"#.to_vec(),
    );
    // 5-col canonical 120×128 walk+run sheet for player (col 0 green, col 1 red)
    sheet_files.insert(
        "gfx/overworld/player/sheet.png".into(),
        png_bytes(120, 128, |x, _y| {
            if x < 24 {
                [0x10, 0xE0, 0x40, 0xFF]
            } else {
                [0xE0, 0x10, 0x20, 0xFF]
            }
        }),
    );
    sheet_files.insert(
        "data/maps/Town/script.scene".into(),
        br#"game_scene Town {}"#.to_vec(),
    );
    let sheet_proj =
        LoadedProject::load_with_files(Arc::new(MemoryFiles::new(sheet_files))).unwrap();
    let mut sheet_game = RunnerGame::new(
        sheet_proj,
        RunnerOptions {
            headless: true,
            ..RunnerOptions::default()
        },
    )
    .unwrap();
    // Export save, add flag + injured Aria with `life_charm` equipped, import,
    // then delete flag -> `import_save` must clear the deleted flag AND
    // `heal_party_to_full` must heal Aria to 100 + 25 = 125 HP and 20 + 10 = 30 MP!
    let mut doc: serde_json::Value =
        serde_json::from_str(&sheet_game.export_save().unwrap()).unwrap();
    doc["flags"] = serde_json::json!({ "TEMP_DEBUG_FLAG": true, "KEEP_ME": true });
    doc["party"] = serde_json::json!([
        {
            "id": "aria",
            "hp": 10,
            "mp": 2,
            "status": "poison",
            "level": 1,
            "equipment": { "accessory": "life_charm" }
        }
    ]);
    assert!(sheet_game.import_save(&doc.to_string()));
    assert!(sheet_game.flag("TEMP_DEBUG_FLAG"));
    doc["flags"] = serde_json::json!({ "KEEP_ME": true });
    assert!(sheet_game.import_save(&doc.to_string()));
    assert!(
        !sheet_game.flag("TEMP_DEBUG_FLAG"),
        "import_save must remove flags deleted from the save payload"
    );
    assert!(sheet_game.flag("KEEP_ME"));
    sheet_game.heal_party_to_full();
    let healed = sheet_game.snapshot_save().party.unwrap();
    assert_eq!(healed[0].hp, 125, "100 base + 25 equipment hpBonus");
    assert_eq!(healed[0].mp, 30, "20 base + 10 equipment mpBonus");
    assert_eq!(healed[0].status, None);
}

#[test]
fn round7_split_apu_gains_victory_only_bgm_storyline_prefix_and_custom_audio_dir() {
    // 1. Custom `audioDir: "bgm_custom"`, victory-only BGM (`battle.music` omitted,
    //    `battle.victoryMusic` set), independent chiptune BGM vs SFX gain isolation,
    //    and `@storyline("storyline_help")` subroutine prefix preservation!
    let mut files = HashMap::new();
    files.insert(
        ".dotzuki-editor.json".into(),
        serde_json::to_vec(&serde_json::json!({
            "name": "Round 7 Audio & Prefix",
            "dataRoot": "./data",
            "activities": [
                { "id": "maps", "type": "map", "enabled": true, "config": { "mapsDir": "maps" } },
                { "id": "scripts", "type": "script", "enabled": true, "config": { "scriptsDir": "maps", "extension": ".scene" } },
                { "id": "audio", "type": "audio", "enabled": true, "config": { "audioDir": "bgm_custom" } },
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
            "game": { "entryMap": "Town" },
            "battle": {
                "party": { "table": "heroes" },
                "enemies": { "table": "monsters" },
                "skills": { "table": "spells" },
                "victoryMusic": "fanfare"
            }
        }))
        .unwrap(),
    );
    files.insert(
        "data/maps/Town/map.tmx.json".into(),
        simple_tmx(6, 6, Some("town_bgm"), false),
    );
    files.insert("data/maps/Town/tileset.png".into(), flat_tileset_png());
    files.insert(
        "data/maps/Town/script.scene".into(),
        br#"game_scene Town {
  @storyline("help") {
    setFlag("CALLED_WRONG_SHORT_HELP")
  }
  @storyline("storyline_help") {
    setFlag("CALLED_EXACT_STORYLINE_HELP")
  }
  @storyline("fight") {
    @trigger(map = "Town", coords = [3, 3])
    storyline_help()
    startBattle("slime")
  }
}
"#
        .to_vec(),
    );
    files.insert(
        "data/heroes/aria.json".into(),
        br#"{"id":"aria","name":"Aria","hp":80,"atk":60,"def":10,"spd":25,"skills":["slash"]}"#
            .to_vec(),
    );
    files.insert(
        "data/monsters/slime.json".into(),
        br#"{"id":"slime","name":"Slime","hp":15,"atk":5,"def":5,"spd":5,"skills":["slash"]}"#
            .to_vec(),
    );
    files.insert(
        "data/spells/slash.json".into(),
        br#"{"id":"slash","name":"Slash","type":"attack","power":50}"#.to_vec(),
    );
    // Tracks live under custom `data/bgm_custom/` (pulse1 for BGM, pulse2 for SFX)!
    files.insert(
        "data/bgm_custom/town_bgm.json".into(),
        chip_track("town_bgm", "music", 0, true),
    );
    files.insert(
        "data/bgm_custom/fanfare.json".into(),
        chip_track("fanfare", "music", 7, false),
    );
    files.insert(
        "data/bgm_custom/ping.json".into(),
        serde_json::to_vec(&serde_json::json!({
            "id": "ping",
            "kind": "sfx",
            "tempo": 240,
            "channels": [
                {
                    "hw": "pulse2",
                    "commands": [
                        { "type": "note_type", "speed": 8, "param": 190 },
                        { "type": "octave", "value": 5 },
                        { "type": "note", "pitch": 4, "length": 8 },
                        { "type": "sound_ret" }
                    ]
                }
            ]
        }))
        .unwrap(),
    );

    let proj = LoadedProject::load_with_files(Arc::new(MemoryFiles::new(files))).unwrap();
    let mut game = RunnerGame::new(
        proj,
        RunnerOptions {
            headless: true,
            pcm_audio: true,
            rng_script: Some(vec![10, 10, 1]),
            ..RunnerOptions::default()
        },
    )
    .unwrap();

    // Custom `audioDir` loaded `town_bgm`!
    assert_eq!(game.audio().current_music_id(), Some("town_bgm"));

    // Split chiptune APU gains: mute BGM (0.0) while SFX is 1.0 -> music alone
    // renders complete silence, and triggering SFX on pulse2 renders ONLY the SFX
    // without leaking muted pulse1 music!
    game.audio_mut().set_bgm_volume(0.0);
    game.audio_mut().set_sfx_volume(1.0);
    step_frame(&mut game, 0);
    let silent_bgm = game.render_audio(256);
    assert!(
        silent_bgm.iter().all(|s| s.abs() < 1e-6),
        "muted BGM must render silence"
    );
    game.audio_mut().play_sound("ping");
    step_frame(&mut game, 0);
    let sfx_only = game.render_audio(256);
    assert!(
        sfx_only.iter().any(|s| s.abs() > 1e-4),
        "SFX at volume 1.0 must remain audible while BGM is muted"
    );
    // Now mute SFX (0.0) mid-ping while BGM stays 0.0 -> both silent!
    game.audio_mut().set_sfx_volume(0.0);
    let both_muted = game.render_audio(256);
    assert!(
        both_muted.iter().all(|s| s.abs() < 1e-6),
        "muting SFX must silence active SFX channel immediately"
    );
    game.audio_mut().set_bgm_volume(1.0);
    game.audio_mut().set_sfx_volume(1.0);

    // Step onto (3, 3): calls `storyline_help()` (must resolve to `storyline_storyline_help`,
    // NOT `storyline_help` / `help`!) and enters battle with ONLY `victoryMusic` configured ->
    // `town_bgm` MUST keep playing throughout the battle until victory narration!
    game.debug_place(2, 3, Direction::Right);
    for _ in 0..12 {
        if game.battle().is_some() {
            break;
        }
        step_frame(&mut game, GbButton::Right.bit_mask());
    }
    assert!(game.battle().is_some());
    assert!(game.flag("CALLED_EXACT_STORYLINE_HELP"));
    assert!(!game.flag("CALLED_WRONG_SHORT_HELP"));
    assert_eq!(
        game.audio().current_music_id(),
        Some("town_bgm"),
        "overworld BGM must continue playing during battle when battle.music is unset"
    );

    // Win the battle -> switches to `fanfare` during victory narration, then restores `town_bgm`!
    press_btn(&mut game, GbButton::A); // Fight
    press_btn(&mut game, GbButton::A); // Slash KOs Slime
    assert!(game.battle().unwrap().is_victory_narration());
    assert_eq!(game.audio().current_music_id(), Some("fanfare"));
    while game.battle().is_some() {
        press_btn(&mut game, GbButton::A);
    }
    assert_eq!(game.audio().current_music_id(), Some("town_bgm"));
}

#[test]
fn round8_incompatible_save_overwrite_protection_and_clear_weather_battle_separation() {
    // 1. Incompatible / newer-version save file in Slot 0 (`version: 99`, or corrupt bytes):
    //    `GameSave::load` returns `None`, so `occupied == false`, YET `file_exists == true`.
    //    Starting `New Game` MUST skip Slot 0 and pick genuinely absent Slot 1 without
    //    touching Slot 0's bytes; and when all 3 slots exist on disk (even if unloadable),
    //    `New Game` MUST enter `NewGameOverwriteSlots` confirmation!
    let tmp = TestDir::new("incompat-save-protect");
    let save_base = tmp.path().join(".dotzuki-save.json");
    let slot0_path = dotzuki_runner::save::slot_path(&save_base, 0);
    let slot1_path = dotzuki_runner::save::slot_path(&save_base, 1);
    let slot2_path = dotzuki_runner::save::slot_path(&save_base, 2);

    let future_save_bytes = br#"{"version":99,"futurePayload":"DO_NOT_DESTROY"}"#;
    std::fs::write(&slot0_path, future_save_bytes).unwrap();

    let mut title_files = HashMap::new();
    title_files.insert(
        ".dotzuki-editor.json".into(),
        serde_json::to_vec(&serde_json::json!({
            "name": "Save Guard Test",
            "dataRoot": "./data",
            "activities": [
                { "id": "maps", "type": "map", "enabled": true, "config": { "mapsDir": "maps" } }
            ],
            "game": { "entryMap": "Town", "titleScreen": true }
        }))
        .unwrap(),
    );
    title_files.insert(
        "data/maps/Town/map.tmx.json".into(),
        simple_tmx(6, 6, None, false),
    );
    title_files.insert("data/maps/Town/tileset.png".into(), flat_tileset_png());

    let mem: Arc<dyn dotzuki_runner::ProjectFiles> = Arc::new(MemoryFiles::new(title_files));
    let mut game1 = RunnerGame::new(
        LoadedProject::load_with_files(Arc::clone(&mem)).unwrap(),
        RunnerOptions {
            headless: true,
            write_saves: true,
            save_file: Some(save_base.clone()),
            ..RunnerOptions::default()
        },
    )
    .unwrap();
    assert!(game1.in_title_screen());
    let slots = game1.save_slots();
    assert!(!slots[0].occupied && slots[0].file_exists);
    assert!(!slots[1].occupied && !slots[1].file_exists);
    // No compatible saves -> Root rows = ["New Game", "Options"], cursor = 0
    press_btn(&mut game1, GbButton::A); // New Game -> must select empty Slot 1, NOT Slot 0!
    assert!(!game1.in_title_screen());
    assert_eq!(
        game1.active_save_slot(),
        1,
        "New Game must not silently clobber an incompatible/corrupt save file in Slot 0"
    );
    game1.save_to_slot(1);
    assert_eq!(
        std::fs::read(&slot0_path).unwrap(),
        future_save_bytes,
        "Slot 0's incompatible save file must remain byte-identical on disk"
    );

    // Now write a corrupt file into Slot 2 so all 3 slots have files on disk (0=v99, 1=v1, 2=corrupt):
    // `New Game` MUST open `NewGameOverwriteSlots` (showing `(incompatible save)` for Slots 1 & 3)
    // instead of auto-overwriting Slot 0 or Slot 2!
    std::fs::write(&slot2_path, b"{corrupt-json").unwrap();
    assert!(slot1_path.exists());
    let mut game2 = RunnerGame::new(
        LoadedProject::load_with_files(mem).unwrap(),
        RunnerOptions {
            headless: true,
            write_saves: true,
            save_file: Some(save_base),
            ..RunnerOptions::default()
        },
    )
    .unwrap();
    assert!(game2.in_title_screen());
    // Slot 1 is compatible -> default cursor is `Continue` (row 1); move Up to `New Game` (row 0)
    press_btn(&mut game2, GbButton::Up);
    press_btn(&mut game2, GbButton::A);
    assert!(
        game2.in_title_screen(),
        "when all 3 slots have files on disk, New Game must stay on Title Screen for slot overwrite confirmation"
    );
    let slot_lines = game2.title_lines().unwrap();
    assert!(
        slot_lines[0].contains("incompatible save"),
        "expected incompatible save label for Slot 1, got: {slot_lines:?}"
    );
    assert!(
        slot_lines[2].contains("incompatible save"),
        "expected incompatible save label for Slot 3, got: {slot_lines:?}"
    );

    // 2. `clearWeather()` on a map with declarative `"weather": "acid_rain"` in `objects.json`
    //    where `"acid_rain"` ALSO names a RON `Weather` effect:
    //    `overworld_weather()` restores `"acid_rain"` visually, while `pending_weather` is
    //    cleared so the next battle does NOT execute `"acid_rain"` residual damage!
    let mut wfiles = build_wild_test_files();
    wfiles.insert(
        "data/maps/Town/objects.json".into(),
        serde_json::to_vec(&serde_json::json!({
            "weather": "acid_rain",
            "npcs": []
        }))
        .unwrap(),
    );
    wfiles.insert(
        "data/rules.ron".into(),
        br#"Ruleset(
            stats: ["hp", "attack", "defense", "speed"],
            types: ["None"],
            resources: ["mp"],
            type_chart: [],
            effects: [
                Effect(id: "acid_rain", kind: Weather, hooks: [
                    Hook(on: "Residual", do: [
                        DamageFraction(num: 1, den: 2, of: MaxHp, target: Target),
                    ]),
                ]),
            ],
        )"#
        .to_vec(),
    );
    let mut wmanifest: serde_json::Value =
        serde_json::from_slice(&wfiles[".dotzuki-editor.json"]).unwrap();
    wmanifest["battle"]["rules"] = serde_json::json!("data/rules.ron");
    wmanifest["activities"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "id": "scripts",
            "type": "script",
            "enabled": true,
            "config": { "scriptsDir": "maps", "extension": ".scene" }
        }));
    wfiles.insert(
        ".dotzuki-editor.json".into(),
        serde_json::to_vec(&wmanifest).unwrap(),
    );
    // Give Slime weak attack (1 ATK) and 200 HP so turn 1 ends without KO, allowing
    // `Weather` `Residual` hooks to run if armed (1/2 MaxHp = 50 damage!).
    wfiles.insert(
        "data/monsters/slime.json".into(),
        br#"{"id":"slime","name":"Slime","hp":200,"atk":1,"def":10,"spd":5,"skills":["tackle"]}"#
            .to_vec(),
    );
    wfiles.insert(
        "data/maps/Town/script.scene".into(),
        br#"game_scene Town {
  @storyline("clear_and_fight") {
    @trigger(map = "Town", on_enter = true)
    setWeather("acid_rain")
    clearWeather()
    startBattle("slime")
  }
}
"#
        .to_vec(),
    );

    let wproj = LoadedProject::load_with_files(Arc::new(MemoryFiles::new(wfiles))).unwrap();
    let mut wgame = RunnerGame::new(
        wproj,
        RunnerOptions {
            headless: true,
            rng_script: Some(vec![10; 32]),
            ..RunnerOptions::default()
        },
    )
    .unwrap();
    assert_eq!(
        wgame.overworld_weather(),
        Some("acid_rain"),
        "clearWeather() must restore the map's declarative visual weather"
    );
    assert!(wgame.battle().is_some());
    while !wgame.battle().unwrap().in_menu() {
        press_btn(&mut wgame, GbButton::A);
    }
    press_btn(&mut wgame, GbButton::A); // Fight
    press_btn(&mut wgame, GbButton::A); // Use first skill -> runs full turn + Residual phase!
    while wgame.battle().is_some() && !wgame.battle().unwrap().in_menu() {
        press_btn(&mut wgame, GbButton::A);
    }
    let hero_hp_after_turn1 = wgame.battle().unwrap().party()[0].hp;
    assert!(
        hero_hp_after_turn1 > 80,
        "cleared battle weather must NOT run `acid_rain` 50%-MaxHp residual hook; got hero HP {hero_hp_after_turn1}/100"
    );
}

#[cfg(feature = "script-boa")]
#[test]
fn round9_title_continue_32px_tile_size_and_portrait_inline_precedence() {
    // 1. Project with `titleScreen: true` and a 32×32 tile map (`tilewidth: 32, tileheight: 32`):
    //    Continuing a save from the Title Screen must initialize `OverworldActor` with the
    //    loaded map's 32px tile size (not the 16px placeholder), so a 1-tile walk takes the
    //    full 16 frames (32px @ 2px/frame) and renders at true 32px world coordinates!
    let tmp = TestDir::new("continue-32px-tiles");
    let save_path = tmp.path().join(".dotzuki-save.json");
    let mut files32 = HashMap::new();
    files32.insert(
        ".dotzuki-editor.json".into(),
        serde_json::to_vec(&serde_json::json!({
            "name": "32px Title Continue",
            "dataRoot": "./data",
            "activities": [
                { "id": "maps", "type": "map", "enabled": true, "config": { "mapsDir": "maps" } },
                { "id": "scripts", "type": "script", "enabled": true, "config": { "scriptsDir": "maps", "extension": ".scene" } }
            ],
            "game": { "entryMap": "Plaza32", "titleScreen": true }
        }))
        .unwrap(),
    );
    files32.insert(
        "data/maps/Plaza32/map.tmx.json".into(),
        serde_json::to_vec(&serde_json::json!({
            "width": 8,
            "height": 8,
            "tilewidth": 32,
            "tileheight": 32,
            "layers": [
                { "name": "ground", "type": "tilelayer", "width": 8, "height": 8, "visible": true, "opacity": 1.0, "data": vec![1u32; 64] }
            ],
            "tilesets": [
                { "firstgid": 1, "name": "t32", "tilewidth": 32, "tileheight": 32, "tilecount": 1, "columns": 1, "image": "tileset.png", "imagewidth": 32, "imageheight": 32 }
            ]
        }))
        .unwrap(),
    );
    files32.insert(
        "data/maps/Plaza32/tileset.png".into(),
        png_bytes(32, 32, |_, _| [0x30, 0x70, 0x50, 0xFF]),
    );
    // Distinct 16×16 portraits for Aria (red), Bryn (blue), and Guide (green)
    files32.insert(
        "gfx/portraits/aria.png".into(),
        png_bytes(16, 16, |_, _| [0xF0, 0x10, 0x10, 0xFF]),
    );
    files32.insert(
        "gfx/portraits/bryn.png".into(),
        png_bytes(16, 16, |_, _| [0x10, 0x20, 0xF0, 0xFF]),
    );
    files32.insert(
        "gfx/portraits/guide.png".into(),
        png_bytes(16, 16, |_, _| [0x10, 0xE0, 0x20, 0xFF]),
    );
    // Both Native (`native_check` @ (3, 2)) and Boa fallback (`boa_check` @ (4, 2),
    // forced onto Boa via `delay("0")` string-coercion call) run the exact same
    // `setPortrait("aria")` -> `@speaker("Bryn", portrait = "bryn")` -> `@speaker("Guide")` sequence!
    files32.insert(
        "data/maps/Plaza32/script.scene".into(),
        br#"game_scene Plaza32 {
  @storyline("native_check") {
    @trigger(map = "Plaza32", coords = [4, 2])
    setPortrait("aria")
    @speaker("Bryn", portrait = "bryn") { "Inline wins in Native!" }
    @speaker("Guide") { "Next line uses Guide!" }
  }
  @storyline("boa_check") {
    @trigger(map = "Plaza32", coords = [5, 2])
    delay("0")
    setPortrait("aria")
    @speaker("Bryn", portrait = "bryn") { "Inline wins in Boa!" }
    @speaker("Guide") { "Next line uses Guide!" }
  }
}
"#
        .to_vec(),
    );

    let saved = dotzuki_runner::GameSave {
        version: dotzuki_runner::save::SAVE_VERSION,
        map: Some("Plaza32".into()),
        player: dotzuki_runner::save::PlayerSave {
            x: 3,
            y: 2,
            facing: "right".into(),
            level: 0,
        },
        heal_point: None,
        flags: HashMap::new(),
        lang: Some("en".into()),
        party: None,
        inventory: None,
        money: Some(100),
        party_roster: None,
        object_states: HashMap::new(),
        vars: HashMap::new(),
        mounted_ui: Vec::new(),
        completed_storylines: Default::default(),
        play_time_secs: 10,
        scripted_weather: None,
        scripted_ambient_tint: None,
        active_weather: None,
        active_ambient_tint: None,
        npc_states: Vec::new(),
    };
    saved.write_slot(&save_path, 0).unwrap();

    let proj = LoadedProject::load_with_files(Arc::new(MemoryFiles::new(files32))).unwrap();
    let mut game = RunnerGame::new(
        proj,
        RunnerOptions {
            headless: true,
            save_file: Some(save_path),
            ..RunnerOptions::default()
        },
    )
    .unwrap();
    assert!(game.in_title_screen());
    // Default cursor is `Continue` (row 1); press A -> ContinueSlots -> press A on Slot 1!
    press_btn(&mut game, GbButton::A);
    press_btn(&mut game, GbButton::A);
    assert!(!game.in_title_screen());
    assert_eq!(game.player_tile(), (3, 2));
    assert_eq!(
        game.current_tile_walk_frames(),
        16,
        "32px map walk step should require 16 frames"
    );

    // Tap Right for 1 frame to initiate 1-tile walk from (3, 2) -> (4, 2):
    // after 7 idle frames (total 8 frames — enough to finish a 16px step!),
    // the 32px actor MUST still be mid-step (`is_player_moving() == true`)!
    step_frame(&mut game, GbButton::Right.bit_mask());
    for _ in 0..7 {
        step_frame(&mut game, 0);
    }
    assert!(
        game.is_player_moving(),
        "32px actor restored from Title Continue must still be mid-step after 8 frames (not moving at 16px tile size)"
    );
    while game.is_player_moving() {
        step_frame(&mut game, 0);
    }
    assert_eq!(game.player_tile(), (4, 2));

    // Helper counting pure red (Aria), pure blue (Bryn), and pure green (Guide) portrait pixels
    let count_portrait_colors = |g: &mut RunnerGame| -> (usize, usize, usize) {
        let (sw, sh) = g.screen_size();
        let mut fb = FrameBuffer::new(RenderConfig::new(sw, sh), Rgba::BLACK);
        g.draw(&mut fb);
        let (mut red, mut blue, mut green) = (0usize, 0usize, 0usize);
        for px in fb.data.chunks_exact(4) {
            if px[0] > 200 && px[1] < 40 && px[2] < 40 {
                red += 1;
            } else if px[2] > 200 && px[0] < 40 && px[1] < 50 {
                blue += 1;
            } else if px[1] > 190 && px[0] < 40 && px[2] < 50 {
                green += 1;
            }
        }
        (red, blue, green)
    };

    // Native storyline triggered at (4, 2): Line 1 MUST show Bryn (blue, 0 red Aria!),
    // and Line 2 MUST show Guide (green, 0 red Aria & 0 blue Bryn)!
    assert!(
        game.dialogue_text()
            .is_some_and(|t| t.contains("Inline wins in Native!")),
        "got: {:?}",
        game.dialogue_text()
    );
    let (n_red1, n_blue1, _) = count_portrait_colors(&mut game);
    assert!(
        n_blue1 >= 64 && n_red1 == 0,
        "Native: inline portrait='bryn' must override armed setPortrait('aria'), got red={n_red1}, blue={n_blue1}"
    );
    press_btn(&mut game, GbButton::A);
    assert!(
        game.dialogue_text()
            .is_some_and(|t| t.contains("Next line uses Guide!")),
        "got: {:?}",
        game.dialogue_text()
    );
    let (n_red2, n_blue2, n_green2) = count_portrait_colors(&mut game);
    assert!(
        n_green2 >= 64 && n_red2 == 0 && n_blue2 == 0,
        "Native: consumed portraits must not leak to next line, got red={n_red2}, blue={n_blue2}, green={n_green2}"
    );
    press_btn(&mut game, GbButton::A);
    assert!(game.dialogue_text().is_none());

    // Step Right onto (5, 2) -> triggers `boa_check` (Boa engine): identical behavior!
    step_frame(&mut game, GbButton::Right.bit_mask());
    while game.is_player_moving() {
        step_frame(&mut game, 0);
    }
    // Pump past `delay(0)` frame if suspended on Delay
    if game.dialogue_text().is_none() {
        step_frame(&mut game, 0);
    }
    assert!(
        game.dialogue_text()
            .is_some_and(|t| t.contains("Inline wins in Boa!")),
        "got: {:?}",
        game.dialogue_text()
    );
    let (b_red1, b_blue1, _) = count_portrait_colors(&mut game);
    assert!(
        b_blue1 >= 64 && b_red1 == 0,
        "Boa: inline portrait='bryn' must override armed setPortrait('aria'), got red={b_red1}, blue={b_blue1}"
    );
    press_btn(&mut game, GbButton::A);
    let (b_red2, b_blue2, b_green2) = count_portrait_colors(&mut game);
    assert!(
        b_green2 >= 64 && b_red2 == 0 && b_blue2 == 0,
        "Boa: consumed portraits must not leak to next line, got red={b_red2}, blue={b_blue2}, green={b_green2}"
    );
}

#[cfg(feature = "script-boa")]
#[test]
fn round10_title_music_stops_on_unscored_exit_and_portrait_var_interpolation_parity() {
    // 1. Exiting a Title Screen with `game.titleMusic = "title_bgm"` into an
    //    unscored map (`music` unset) via EITHER `New Game` or `Continue` MUST
    //    stop `"title_bgm"` rather than leaving it playing indefinitely!
    let tmp = TestDir::new("title-music-unscored-stop");
    let save_path = tmp.path().join(".dotzuki-save.json");
    let mut files = HashMap::new();
    files.insert(
        ".dotzuki-editor.json".into(),
        serde_json::to_vec(&serde_json::json!({
            "name": "Title Music Stop Test",
            "dataRoot": "./data",
            "activities": [
                { "id": "maps", "type": "map", "enabled": true, "config": { "mapsDir": "maps" } },
                { "id": "scripts", "type": "script", "enabled": true, "config": { "scriptsDir": "maps", "extension": ".scene" } },
                { "id": "audio", "type": "audio", "enabled": true, "config": { "audioDir": "audio" } }
            ],
            "game": {
                "entryMap": "QuietField",
                "titleScreen": true,
                "titleMusic": "title_bgm"
            }
        }))
        .unwrap(),
    );
    files.insert(
        "data/maps/QuietField/map.tmx.json".into(),
        simple_tmx(6, 6, None, false),
    );
    files.insert(
        "data/maps/QuietField/tileset.png".into(),
        flat_tileset_png(),
    );
    files.insert(
        "data/audio/title_bgm.json".into(),
        chip_track("title_bgm", "music", 2, true),
    );
    // Portraits: `aria_happy.png` (red) vs `bryn.png` (blue).
    // When `portraitId = "aria_{mood}"` (a dynamic variable holding braces),
    // BOTH Native and Boa must treat `portrait = portraitId` identically as the
    // literal string `"aria_{mood}"` (falling back to no portrait, NOT resolving
    // `aria_happy.png` only in Native!), while direct string literal
    // `portrait = "aria_{mood}"` resolves `aria_happy.png` in BOTH Native and Boa!
    files.insert(
        "gfx/portraits/aria_happy.png".into(),
        png_bytes(16, 16, |_, _| [0xF0, 0x10, 0x10, 0xFF]),
    );
    files.insert(
        "data/maps/QuietField/script.scene".into(),
        br#"game_scene QuietField {
  @variables {
    mood = "happy"
    portraitId = "aria_{mood}"
  }
  @storyline("native_expr") {
    @trigger(map = "QuietField", coords = [2, 2])
    @speaker("Narrator", portrait = portraitId) { "Var portrait in Native" }
    @speaker("Narrator", portrait = "aria_{mood}") { "Literal portrait in Native" }
  }
  @storyline("boa_expr") {
    @trigger(map = "QuietField", coords = [3, 2])
    delay("0")
    @speaker("Narrator", portrait = portraitId) { "Var portrait in Boa" }
    @speaker("Narrator", portrait = "aria_{mood}") { "Literal portrait in Boa" }
  }
}
"#
        .to_vec(),
    );

    let mem: Arc<dyn dotzuki_runner::ProjectFiles> = Arc::new(MemoryFiles::new(files));

    // A) New Game from Title Screen -> unscored `QuietField` stops `title_bgm`!
    let mut ng_game = RunnerGame::new(
        LoadedProject::load_with_files(Arc::clone(&mem)).unwrap(),
        RunnerOptions {
            headless: true,
            pcm_audio: true,
            write_saves: true,
            save_file: Some(save_path.clone()),
            ..RunnerOptions::default()
        },
    )
    .unwrap();
    assert!(ng_game.in_title_screen());
    assert_eq!(ng_game.audio().current_music_id(), Some("title_bgm"));
    press_btn(&mut ng_game, GbButton::A); // New Game
    assert!(!ng_game.in_title_screen());
    assert_eq!(
        ng_game.audio().current_music_id(),
        None,
        "titleMusic must stop when New Game enters an unscored map"
    );
    ng_game.debug_place(1, 2, Direction::Right);
    ng_game.save_to_slot(0);

    // B) Continue from Title Screen -> unscored `QuietField` ALSO stops `title_bgm`!
    let mut cont_game = RunnerGame::new(
        LoadedProject::load_with_files(mem).unwrap(),
        RunnerOptions {
            headless: true,
            pcm_audio: true,
            save_file: Some(save_path),
            ..RunnerOptions::default()
        },
    )
    .unwrap();
    assert!(cont_game.in_title_screen());
    assert_eq!(cont_game.audio().current_music_id(), Some("title_bgm"));
    press_btn(&mut cont_game, GbButton::A); // Continue -> ContinueSlots
    press_btn(&mut cont_game, GbButton::A); // Load Slot 1
    assert!(!cont_game.in_title_screen());
    assert_eq!(
        cont_game.audio().current_music_id(),
        None,
        "titleMusic must stop when Continue loads an unscored map"
    );

    let count_red_px = |g: &mut RunnerGame| -> usize {
        let (sw, sh) = g.screen_size();
        let mut fb = FrameBuffer::new(RenderConfig::new(sw, sh), Rgba::BLACK);
        g.draw(&mut fb);
        fb.data
            .chunks_exact(4)
            .filter(|px| px[0] > 200 && px[1] < 40 && px[2] < 40)
            .count()
    };

    // Step Right from (1, 2) -> (2, 2) (`native_expr`):
    step_frame(&mut cont_game, GbButton::Right.bit_mask());
    while cont_game.is_player_moving() {
        step_frame(&mut cont_game, 0);
    }
    assert_eq!(
        count_red_px(&mut cont_game),
        0,
        "Native: variable expression `portrait = portraitId` must not double-interpolate `{{mood}}`"
    );
    press_btn(&mut cont_game, GbButton::A);
    assert!(
        count_red_px(&mut cont_game) >= 64,
        "Native: string literal `portrait = \"aria_{{mood}}\"` must interpolate `{{mood}}`"
    );
    press_btn(&mut cont_game, GbButton::A);

    // Step Right from (2, 2) -> (3, 2) (`boa_expr`): identical to Native!
    step_frame(&mut cont_game, GbButton::Right.bit_mask());
    while cont_game.is_player_moving() {
        step_frame(&mut cont_game, 0);
    }
    if cont_game.dialogue_text().is_none() {
        step_frame(&mut cont_game, 0);
    }
    assert_eq!(
        count_red_px(&mut cont_game),
        0,
        "Boa: variable expression `portrait = portraitId` must match Native (0 red px)"
    );
    press_btn(&mut cont_game, GbButton::A);
    assert!(
        count_red_px(&mut cont_game) >= 64,
        "Boa: string literal `portrait = \"aria_{{mood}}\"` must match Native (>=64 red px)"
    );
}

#[test]
fn round11_coord_trigger_declaring_scene_and_priority_plus_import_save_weather_tint_reset() {
    // 1. Coordinate trigger dispatch must:
    //    (a) honor `priority` (descending) over compilation order when multiple
    //        eligible `@trigger(coords = ...)` routes share a tile, and
    //    (b) preserve the route's declaring scene even when the map's local
    //        `Town/script.scene` exports a `@storyline(...)` with the SAME name
    //        (both from source files AND from a packed `.dzpk` bundle!).
    let mut files: std::collections::BTreeMap<String, Vec<u8>> = std::collections::BTreeMap::new();
    files.insert(
        ".dotzuki-editor.json".into(),
        serde_json::to_vec(&serde_json::json!({
            "name": "Coord Priority & Scene Owner",
            "dataRoot": "./data",
            "activities": [
                { "id": "maps", "type": "map", "enabled": true, "config": { "mapsDir": "maps" } },
                { "id": "scripts", "type": "script", "enabled": true, "config": { "scriptsDir": "maps", "extension": ".scene" } }
            ],
            "game": { "entryMap": "Town", "scenesDir": "assets/scenes" }
        }))
        .unwrap(),
    );
    files.insert(
        "data/maps/Town/map.tmx.json".into(),
        simple_tmx(6, 6, None, false),
    );
    files.insert("data/maps/Town/tileset.png".into(), flat_tileset_png());
    // `assets/scenes/a_early.scene` sorts BEFORE `assets/scenes/z_quest.scene`:
    // `a_early.scene` declares a low-priority fallback (`priority = 1`) at (3, 2);
    // `Town/script.scene` exports a colliding `@storyline("ambush")` (NO trigger!);
    // `z_quest.scene` declares `@storyline("ambush")` with `@trigger(map = "Town", coords = [3, 2], priority = 10, after = "QUEST_READY")`!
    files.insert(
        "assets/scenes/a_early.scene".into(),
        br#"game_scene EarlyFallback {
  @storyline("fallback_step") {
    @trigger(map = "Town", coords = [3, 2], priority = 1)
    setFlag("RAN_LOW_PRIORITY_FALLBACK")
  }
}
"#
        .to_vec(),
    );
    files.insert(
        "data/maps/Town/script.scene".into(),
        br#"game_scene Town {
  @storyline("ambush") {
    setFlag("WRONG_LOCAL_TOWN_AMBUSH")
  }
  @storyline("arm_storm") {
    @trigger(map = "Town", coords = [1, 4])
    setWeather("rain")
    setAmbientTint("night")
  }
}
"#
        .to_vec(),
    );
    files.insert(
        "assets/scenes/z_quest.scene".into(),
        br#"game_scene QuestChapter {
  @storyline("ambush") {
    @trigger(map = "Town", coords = [3, 2], priority = 10, after = "QUEST_READY")
    setFlag("RAN_EXTERNAL_QUEST_AMBUSH")
  }
}
"#
        .to_vec(),
    );

    // Pack into a `.dzpk` archive to verify both `compiled_scenes::VERSION` v4
    // serialization AND runtime dispatch!
    let dzpk = dotzuki_runner::pack::encode_project_pack(&files, serde_json::json!({})).unwrap();
    let packed_files: Arc<dyn dotzuki_runner::ProjectFiles> =
        Arc::new(dotzuki_runner::PackFiles::from_bytes(dzpk).unwrap());
    let proj = LoadedProject::load_with_files(packed_files).unwrap();
    let mut game = RunnerGame::new(
        proj,
        RunnerOptions {
            headless: true,
            ..RunnerOptions::default()
        },
    )
    .unwrap();

    // Capture a clean pre-storm save snapshot on clear `Town` (`weather: None`, `ambientTint: None`)
    game.debug_place(2, 2, Direction::Right);
    let clean_save = game.export_save().unwrap();

    // Before `QUEST_READY`: stepping onto (3, 2) runs `EarlyFallback::fallback_step` (priority 1)
    step_frame(&mut game, GbButton::Right.bit_mask());
    while game.is_player_moving() {
        step_frame(&mut game, 0);
    }
    assert!(game.flag("RAN_LOW_PRIORITY_FALLBACK"));
    assert!(!game.flag("RAN_EXTERNAL_QUEST_AMBUSH"));
    assert!(!game.flag("WRONG_LOCAL_TOWN_AMBUSH"));

    // Now set `QUEST_READY = true`, place back at (2, 2), and step onto (3, 2):
    // `QuestChapter::ambush` (`priority = 10`) MUST beat `EarlyFallback::fallback_step` (`priority = 1`)
    // AND execute `QuestChapter::ambush` (NOT `Town::ambush`!)!
    let mut ready_doc: serde_json::Value = serde_json::from_str(&clean_save).unwrap();
    ready_doc["flags"] = serde_json::json!({ "QUEST_READY": true });
    assert!(game.import_save(&ready_doc.to_string()));
    step_frame(&mut game, GbButton::Right.bit_mask());
    while game.is_player_moving() {
        step_frame(&mut game, 0);
    }
    assert!(
        game.flag("RAN_EXTERNAL_QUEST_AMBUSH"),
        "high-priority external coordinate route must activate QuestChapter::ambush"
    );
    assert!(
        !game.flag("WRONG_LOCAL_TOWN_AMBUSH"),
        "coordinate route must not resolve same-named storyline on Town/script.scene"
    );
    assert!(
        !game.flag("RAN_LOW_PRIORITY_FALLBACK"),
        "priority=10 route must win over earlier-compiled priority=1 fallback"
    );

    // 2. `import_save` (`resume_from`) must reset `scripted_weather`,
    //    `scripted_ambient_tint`, and `pending_weather` before installing the
    //    restored map, so active scripted storm/night tint does not leak!
    let (sw, sh) = game.screen_size();
    let mut baseline_fb = FrameBuffer::new(RenderConfig::new(sw, sh), Rgba::BLACK);
    game.draw(&mut baseline_fb);
    let baseline_corner = [
        baseline_fb.data[0],
        baseline_fb.data[1],
        baseline_fb.data[2],
    ];

    // Step onto (1, 4) to run `arm_storm` (`setWeather("rain")` + `setAmbientTint("night")`)
    game.debug_place(1, 3, Direction::Down);
    step_frame(&mut game, GbButton::Down.bit_mask());
    while game.is_player_moving() {
        step_frame(&mut game, 0);
    }
    assert_eq!(game.overworld_weather(), Some("rain"));
    let mut night_fb = FrameBuffer::new(RenderConfig::new(sw, sh), Rgba::BLACK);
    game.draw(&mut night_fb);
    let night_corner = [night_fb.data[0], night_fb.data[1], night_fb.data[2]];
    assert_ne!(
        night_corner, baseline_corner,
        "night ambient tint should darken the map before import_save"
    );

    // Import `clean_save` -> both `"rain"` weather and `"night"` tint MUST clear!
    assert!(game.import_save(&clean_save));
    assert_eq!(
        game.overworld_weather(),
        None,
        "import_save must clear previous session's scripted weather"
    );
    let mut restored_fb = FrameBuffer::new(RenderConfig::new(sw, sh), Rgba::BLACK);
    game.draw(&mut restored_fb);
    let restored_corner = [
        restored_fb.data[0],
        restored_fb.data[1],
        restored_fb.data[2],
    ];
    assert_eq!(
        restored_corner, baseline_corner,
        "import_save must clear previous session's scripted ambient tint"
    );
}

#[cfg(feature = "script-boa")]
#[test]
fn round14_persisted_mounted_ui_vertical_slice_quest_hud_and_boa_storyline_var_no_shadow() {
    // 1. Verify `examples/vertical-slice` retains `QuestHud` across save + continue
    //    (both `export_save` -> `import_save` AND disk `save_to_slot` -> `load_from_slot`
    //    AND booting a fresh `RunnerGame` via Title Screen `Continue`), even after
    //    recruiting Bryn when `hometown_intro`'s one-time intro flag is already set!
    let vs_root =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/vertical-slice");
    let vs_save = std::env::temp_dir().join(format!(
        "dotzuki-round14-vs-hud-{}.json",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&vs_save);

    let vs_proj = LoadedProject::load(&vs_root).unwrap();
    let mut vs_game = RunnerGame::new(
        vs_proj,
        RunnerOptions {
            headless: true,
            fresh: true,
            write_saves: true,
            save_file: Some(vs_save.clone()),
            ..RunnerOptions::default()
        },
    )
    .unwrap();
    // Dismiss Title Screen (`New Game`), let `showEmotionBubble("player", "!")`
    // finish into Guide's dialogue, and advance through Hometown intro dialogue.
    press_btn(&mut vs_game, GbButton::A);
    for _ in 0..35 {
        if vs_game.dialogue_text().is_some() {
            break;
        }
        step_frame(&mut vs_game, 0);
    }
    assert!(vs_game.dialogue_text().is_some());
    dismiss_all_text(&mut vs_game);
    assert!(vs_game.dialogue_text().is_none());
    assert_eq!(vs_game.mounted_ui_names(), vec!["QuestHud"]);

    // Save to slot 0 and export JSON, then boot a brand-new `RunnerGame` and
    // choose `Continue` from the Title Screen (`load_from_slot(0)`).
    vs_game.save_to_slot(0);
    let exported_vs = vs_game.export_save().expect("overworld save export");
    assert!(
        exported_vs.contains("\"mountedUi\""),
        "exported save JSON must persist mountedUi overlays, got:\n{exported_vs}"
    );

    let vs_proj2 = LoadedProject::load(&vs_root).unwrap();
    let mut vs_continued = RunnerGame::new(
        vs_proj2,
        RunnerOptions {
            headless: true,
            write_saves: false,
            save_file: Some(vs_save.clone()),
            ..RunnerOptions::default()
        },
    )
    .unwrap();
    // Title Screen defaults cursor to `Continue` when Slot 0 is occupied;
    // first A opens the 3-slot picker on Slot 1, second A loads Slot 1!
    press_btn(&mut vs_continued, GbButton::A);
    press_btn(&mut vs_continued, GbButton::A);
    assert!(vs_continued.export_save().is_some());
    assert_eq!(
        vs_continued.mounted_ui_names(),
        vec!["QuestHud"],
        "continuing vertical-slice from Title Screen must keep QuestHud mounted"
    );

    // Also verify `import_save` (`resume_from`) restores `QuestHud` even after `hideScene("")`!
    let vs_proj3 = LoadedProject::load(&vs_root).unwrap();
    let mut vs_imported = RunnerGame::new(
        vs_proj3,
        RunnerOptions {
            headless: true,
            fresh: true,
            external_saves: true,
            ..RunnerOptions::default()
        },
    )
    .unwrap();
    assert!(vs_imported.mounted_ui_names().is_empty());
    assert!(vs_imported.import_save(&exported_vs));
    assert_eq!(
        vs_imported.mounted_ui_names(),
        vec!["QuestHud"],
        "import_save (resume_from) must restore persisted QuestHud overlay"
    );
    let _ = std::fs::remove_file(&vs_save);

    // 2. Verify Native AND Boa parity when local/module variables share names
    //    with generated `storyline_<name>` functions (`storyline_help = 1; help()`).
    let mut files = HashMap::new();
    files.insert(
        ".dotzuki-editor.json".into(),
        serde_json::to_vec(&serde_json::json!({
            "name": "NoShadowParity",
            "dataRoot": "./data",
            "activities": [
                { "id": "maps", "type": "map", "enabled": true, "config": { "mapsDir": "maps" } },
                { "id": "scripts", "type": "script", "enabled": true, "config": { "scriptsDir": "maps", "extension": ".scene" } }
            ],
            "game": { "entryMap": "Town" }
        }))
        .unwrap(),
    );
    files.insert(
        "data/maps/Town/map.tmx.json".into(),
        simple_tmx(5, 5, None, false),
    );
    files.insert("data/maps/Town/tileset.png".into(), flat_tileset_png());
    files.insert(
        "data/maps/Town/script.scene".into(),
        br#"game_scene Town {
  @variables {
    choice = 2
    storyline_modsub = 7
  }
  @storyline("modsub") {
    setFlag("MODSUB_CALLED")
  }
  @storyline("help") {
    setFlag("HELP_CALLED")
  }
  @storyline("boot") {
    @trigger(map = "Town", on_enter = true)
    storyline_help = 1
    @run {
      choice = choice + 3;
      storyline_help = storyline_help + 4;
      storyline_modsub = storyline_modsub + 1;
    }
    help()
    modsub()
    @say("") { "vals={choice},{storyline_help},{storyline_modsub}" }
  }
}
"#
        .to_vec(),
    );

    let proj = LoadedProject::load_with_files(Arc::new(MemoryFiles::new(files))).unwrap();
    let mut game = RunnerGame::new(
        proj,
        RunnerOptions {
            headless: true,
            fresh: true,
            write_saves: false,
            ..RunnerOptions::default()
        },
    )
    .unwrap();
    for _ in 0..8 {
        if game.dialogue_text().is_some() {
            break;
        }
        step_frame(&mut game, 0);
    }
    assert_eq!(game.dialogue_text(), Some("vals=5,5,8"));
    dismiss_all_text(&mut game);
    assert!(
        game.flag("HELP_CALLED"),
        "`storyline_help = 1` + `@run` followed by `help()` must invoke @storyline(\"help\") without shadowing"
    );
    assert!(
        game.flag("MODSUB_CALLED"),
        "`@variables {{ storyline_modsub = 7 }}` + `@run` followed by `modsub()` must invoke @storyline(\"modsub\")"
    );

    // Also run the exact same scene WITHOUT `delay("0")` so the Native AST
    // interpreter backend executes identically!
    let mut native_files = HashMap::new();
    native_files.insert(
        ".dotzuki-editor.json".into(),
        serde_json::to_vec(&serde_json::json!({
            "name": "NoShadowParityNative",
            "dataRoot": "./data",
            "activities": [
                { "id": "maps", "type": "map", "enabled": true, "config": { "mapsDir": "maps" } },
                { "id": "scripts", "type": "script", "enabled": true, "config": { "scriptsDir": "maps", "extension": ".scene" } }
            ],
            "game": { "entryMap": "Town" }
        }))
        .unwrap(),
    );
    native_files.insert(
        "data/maps/Town/map.tmx.json".into(),
        simple_tmx(5, 5, None, false),
    );
    native_files.insert("data/maps/Town/tileset.png".into(), flat_tileset_png());
    native_files.insert(
        "data/maps/Town/script.scene".into(),
        br#"game_scene Town {
  @variables {
    storyline_modsub = 7
  }
  @storyline("modsub") {
    setFlag("MODSUB_CALLED")
  }
  @storyline("help") {
    setFlag("HELP_CALLED")
  }
  @storyline("boot") {
    @trigger(map = "Town", on_enter = true)
    storyline_help = 1
    help()
    modsub()
    @say("") { "vals={storyline_help},{storyline_modsub}" }
  }
}
"#
        .to_vec(),
    );
    let native_proj =
        LoadedProject::load_with_files(Arc::new(MemoryFiles::new(native_files))).unwrap();
    let mut native_game = RunnerGame::new(
        native_proj,
        RunnerOptions {
            headless: true,
            fresh: true,
            write_saves: false,
            ..RunnerOptions::default()
        },
    )
    .unwrap();
    assert_eq!(native_game.dialogue_text(), Some("vals=1,7"));
    dismiss_all_text(&mut native_game);
    assert!(native_game.flag("HELP_CALLED"));
    assert!(native_game.flag("MODSUB_CALLED"));
}

#[test]
fn round16_external_save_title_staging_on_enter_priority_after_party_cursor_cache_and_npc_idle_settle(
) {
    // 1. External-save boot (`boot_external_save`) with `titleScreen: true`
    //    keeps Title Screen open with `Continue`, allows `New Game` / `Options`
    //    OR `Continue`, and reports slot 0 occupied in `save_slots()`.
    let mut ext_files = HashMap::new();
    ext_files.insert(
        ".dotzuki-editor.json".into(),
        serde_json::to_vec(&serde_json::json!({
            "name": "ExtTitlePriority",
            "dataRoot": "./data",
            "gfxRoot": "./gfx",
            "activities": [
                { "id": "maps", "type": "map", "enabled": true, "config": { "mapsDir": "maps" } },
                { "id": "scripts", "type": "script", "enabled": true, "config": { "scriptsDir": "maps", "extension": ".scene" } },
                {
                    "id": "data",
                    "type": "data",
                    "enabled": true,
                    "config": {
                        "tables": [
                            { "id": "heroes", "dir": "heroes", "fields": [] },
                            { "id": "monsters", "dir": "monsters", "fields": [] },
                            { "id": "items", "dir": "items", "fields": [] }
                        ]
                    }
                }
            ],
            "game": { "entryMap": "Town", "titleScreen": true },
            "battle": {
                "party": { "table": "heroes", "starting": ["aria", "bryn"] },
                "enemies": { "table": "monsters" },
                "items": { "table": "items", "starting": { "iron_sword": 1 } }
            }
        }))
        .unwrap(),
    );
    ext_files.insert(
        "data/heroes/aria.json".into(),
        br#"{"id":"aria","name":"Aria","hp":60,"attack":12,"defense":10,"speed":14}"#.to_vec(),
    );
    ext_files.insert(
        "data/heroes/bryn.json".into(),
        br#"{"id":"bryn","name":"Bryn","hp":80,"attack":16,"defense":12,"speed":11}"#.to_vec(),
    );
    ext_files.insert(
        "data/monsters/slime.json".into(),
        br#"{"id":"slime","name":"Slime","hp":20,"attack":5,"defense":5,"speed":5}"#.to_vec(),
    );
    ext_files.insert(
        "data/items/iron_sword.json".into(),
        br#"{"id":"iron_sword","name":"Iron Sword","equipSlot":"weapon","atkBonus":5}"#.to_vec(),
    );
    ext_files.insert(
        "data/maps/Town/map.tmx.json".into(),
        simple_tmx(6, 6, None, false),
    );
    ext_files.insert("data/maps/Town/tileset.png".into(), flat_tileset_png());
    // Distinct 3-column (48×64) NPC walk sheet:
    // col 0 (Idle) = bright green [0x10, 0xE0, 0x20], cols 1 & 2 (Walk) = bright red [0xF0, 0x10, 0x10]!
    ext_files.insert(
        "gfx/overworld/walker.png".into(),
        png_bytes(48, 64, |x, _y| {
            if x < 16 {
                [0x10, 0xE0, 0x20, 0xFF]
            } else {
                [0xF0, 0x10, 0x10, 0xFF]
            }
        }),
    );
    ext_files.insert(
        "data/maps/Town/objects.json".into(),
        serde_json::to_vec(&serde_json::json!({
            "npcs": [
                {
                    "id": 1,
                    "name": "Walker",
                    "x": 1,
                    "y": 1,
                    "facing": "right",
                    "sprite": "walker",
                    "movement": "patrol",
                    "moveInterval": 12,
                    "patrol": [[1, 1], [2, 1]]
                }
            ]
        }))
        .unwrap(),
    );
    // Test `on_enter` priority AND dynamic `after` prerequisite unlocking:
    // - `blocked_quest` (`priority = 50`, `after = "NEVER_READY"`): MUST NOT RUN!
    // - `unlocked_second` (`priority = 30`, `after = "SEED_DONE"`): blocked initially,
    //   then unlocked when `seed_first` (`priority = 20`) sets `SEED_DONE`!
    // - `seed_first` (`priority = 20`): runs FIRST and sets `SEED_DONE`!
    // - `low_last` (`priority = 5`, `after = "UNLOCKED_RAN"`): runs THIRD!
    ext_files.insert(
        "data/maps/Town/script.scene".into(),
        br#"game_scene Town {
  @storyline("blocked_quest") {
    @trigger(map = "Town", on_enter = true, priority = 50, after = "NEVER_READY")
    setFlag("RAN_BLOCKED_QUEST")
  }
  @storyline("low_last") {
    @trigger(map = "Town", on_enter = true, priority = 5, after = "UNLOCKED_RAN")
    setVar("orderLog", getStrVar("orderLog") + "->low")
  }
  @storyline("unlocked_second") {
    @trigger(map = "Town", on_enter = true, priority = 30, after = "SEED_DONE")
    setFlag("UNLOCKED_RAN")
    setVar("orderLog", getStrVar("orderLog") + "->second")
  }
  @storyline("seed_first") {
    @trigger(map = "Town", on_enter = true, priority = 20)
    setFlag("SEED_DONE")
    setVar("orderLog", "first")
  }
}
"#
        .to_vec(),
    );

    struct CountingJsonFiles {
        inner: MemoryFiles,
        json_reads: std::sync::atomic::AtomicUsize,
    }
    impl dotzuki_runner::ProjectFiles for CountingJsonFiles {
        fn read(&self, path: &str) -> anyhow::Result<Vec<u8>> {
            if path.ends_with(".json") {
                self.json_reads.fetch_add(1, Ordering::SeqCst);
            }
            self.inner.read(path)
        }
        fn read_bytes(&self, path: &str) -> anyhow::Result<std::borrow::Cow<'_, [u8]>> {
            if path.ends_with(".json") {
                self.json_reads.fetch_add(1, Ordering::SeqCst);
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

    let counter = Arc::new(CountingJsonFiles {
        inner: MemoryFiles::new(ext_files),
        json_reads: std::sync::atomic::AtomicUsize::new(0),
    });
    let proj = LoadedProject::load_with_files(
        Arc::clone(&counter) as Arc<dyn dotzuki_runner::ProjectFiles>
    )
    .unwrap();
    let mut game = RunnerGame::new(
        proj,
        RunnerOptions {
            headless: true,
            fresh: false,
            external_saves: true,
            ..RunnerOptions::default()
        },
    )
    .unwrap();

    let ext_save = serde_json::json!({
        "version": 3,
        "map": "Town",
        "player": { "x": 4, "y": 4, "facing": "down" },
        "flags": { "FROM_EXTERNAL_SAVE": true }
    })
    .to_string();
    assert!(game.boot_external_save(&ext_save));
    assert!(game.in_title_screen());
    assert!(game.save_slots()[0].occupied);
    assert_eq!(
        game.title_lines(),
        Some(vec![
            "New Game".to_string(),
            "Continue".to_string(),
            "Options".to_string()
        ])
    );

    // Move Up to `New Game` (index 0) and press A: because slot 0 holds a staged
    // external save, Title Screen MUST prompt `ConfirmOverwrite` (defaulting to
    // `Cancel`) instead of silently destroying the host's persisted progress!
    press_btn(&mut game, GbButton::Up);
    press_btn(&mut game, GbButton::A);
    assert!(
        game.in_title_screen(),
        "New Game with a staged external save must enter ConfirmOverwrite"
    );
    assert_eq!(
        game.title_lines(),
        Some(vec!["Cancel".to_string(), "Overwrite Slot 1".to_string()])
    );
    // Confirming the default `Cancel` row returns to Root with external_save intact!
    press_btn(&mut game, GbButton::A);
    assert!(game.in_title_screen());
    assert!(game.save_slots()[0].occupied);
    assert_eq!(
        game.title_lines(),
        Some(vec![
            "New Game".to_string(),
            "Continue".to_string(),
            "Options".to_string()
        ])
    );
    // Now move Up to `New Game`, press A -> Down (`Overwrite Slot 1`) -> A to confirm:
    // starts fresh on Town and fires `dispatch_opening` honoring `priority` + dynamic `after`!
    press_btn(&mut game, GbButton::Up);
    press_btn(&mut game, GbButton::A);
    press_btn(&mut game, GbButton::Down);
    press_btn(&mut game, GbButton::A);
    assert!(!game.in_title_screen());
    assert!(!game.save_slots()[0].occupied);
    assert!(!game.flag("FROM_EXTERNAL_SAVE"));
    assert!(
        !game.flag("RAN_BLOCKED_QUEST"),
        "on_enter route with unsatisfied `after` must not execute"
    );
    assert_eq!(
        game.var("orderLog").and_then(|v| v.as_text()),
        Some("first->second->low"),
        "on_enter routes must sort by priority and unlock dependent `after` routes dynamically"
    );

    // 2. Autonomous patrol NPC must settle back to neutral Idle frame (col 0 = green,
    //    no red walk-frame pixels `[0xF0, 0x10, 0x10, 0xFF]`) after completing a step!
    // MoveInterval is 12, 16px step at 2px/frame takes 8 frames -> by frame 23 it has
    // arrived on (2, 1) and ticked through `IDLE_GRACE == 2` without starting step 2 yet!
    let mut fb_npc = FrameBuffer::new(RenderConfig::new(320, 240), Rgba::BLACK);
    let mut saw_red_walk = false;
    for _ in 0..21 {
        step_frame(&mut game, 0);
        let _ = game.draw_retained(&mut fb_npc);
        if fb_npc
            .data
            .chunks_exact(4)
            .any(|px| px == [0xF0, 0x10, 0x10, 0xFF])
        {
            saw_red_walk = true;
        }
    }
    assert!(
        saw_red_walk,
        "patrolling NPC should display red walk columns while moving"
    );
    // One more idle frame completes `IDLE_GRACE` and invalidates retained framebuffer!
    step_frame(&mut game, 0);
    let _ = game.draw_retained(&mut fb_npc);
    let has_red_after_settle = fb_npc
        .data
        .chunks_exact(4)
        .any(|px| px == [0xF0, 0x10, 0x10, 0xFF]);
    let has_green_idle = fb_npc
        .data
        .chunks_exact(4)
        .any(|px| px == [0x10, 0xE0, 0x20, 0xFF]);
    assert!(
        !has_red_after_settle && has_green_idle,
        "patrolling NPC must settle from red walk frame back to green idle frame between moves"
    );

    // 3. Equip `iron_sword` on Aria ONLY, open Start -> Party (2 members fit without scrolling!):
    //    - Rendered frame changes visibly when pressing Down (gold `'▶'` moves Aria -> Bryn)
    //    - Idle frames in `MenuView::Party` perform ZERO `.json` record reads
    //    - Pressing Right opens Equipment for Bryn (no weapon), NOT Aria (`Iron Sword`)!
    assert!(game.equip_item("aria", "iron_sword"));
    press_btn(&mut game, GbButton::Start);
    press_btn(&mut game, GbButton::A); // Open `MenuView::Party`

    let mut fb_member0 = FrameBuffer::new(RenderConfig::new(320, 240), Rgba::BLACK);
    game.draw(&mut fb_member0);

    // Measure `.json` reads across 10 idle frames in `MenuView::Party`: MUST BE 0!
    counter.json_reads.store(0, Ordering::SeqCst);
    for _ in 0..10 {
        step_frame(&mut game, 0);
    }
    assert_eq!(
        counter.json_reads.load(Ordering::SeqCst),
        0,
        "idle MenuView::Party frames must not re-read or rebuild party detail records"
    );

    // Press Down to select Bryn (member 1): framebuffer MUST visibly update selection indicator!
    press_btn(&mut game, GbButton::Down);
    let mut fb_member1 = FrameBuffer::new(RenderConfig::new(320, 240), Rgba::BLACK);
    game.draw(&mut fb_member1);
    assert_ne!(
        fb_member0.data, fb_member1.data,
        "moving Party selection to Bryn must render a visible selection change even without scrolling"
    );

    // Press Right: opens Equipment for visibly selected Bryn (weapon is `(empty)`, NOT `Iron Sword`)!
    press_btn(&mut game, GbButton::Right);
    let equip_lines = game.menu_lines().expect("Bryn equipment open");
    assert!(
        equip_lines[0].contains("empty") && !equip_lines[0].contains("Iron Sword"),
        "Right from Bryn in Party view must open Bryn's equipment, got: {equip_lines:?}"
    );
}

#[cfg(feature = "modern-audio")]
#[test]
fn round17_regressions_menu_learnset_without_levels_block_and_mid_battle_import_bgm_unwind() {
    fn tiny_wav(freq_hz: f32) -> Vec<u8> {
        let rate = 8000u32;
        let samples = 4000u32;
        let data_len = samples * 2;
        let mut wav = Vec::with_capacity(44 + data_len as usize);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data_len).to_le_bytes());
        wav.extend_from_slice(b"WAVE");
        wav.extend_from_slice(b"fmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&rate.to_le_bytes());
        wav.extend_from_slice(&(rate * 2).to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_len.to_le_bytes());
        for i in 0..samples {
            let v = (i as f32 * 2.0 * std::f32::consts::PI * freq_hz / rate as f32).sin();
            wav.extend_from_slice(&((v * 20000.0) as i16).to_le_bytes());
        }
        wav
    }

    // Project WITHOUT `battle.levels`, hero record has `"level": 5` + level-3 `learnset` skill,
    // and modern WAV tracks for map BGM (`music/town`) and battle BGM (`music/battle`).
    let mut files = HashMap::new();
    files.insert(
        ".dotzuki-editor.json".into(),
        serde_json::to_vec(&serde_json::json!({
            "name": "Round17Parity",
            "dataRoot": "data",
            "game": { "entryMap": "Town" },
            "battle": {
                "music": "music/battle",
                "party": { "table": "party", "starting": ["aria"] },
                "enemies": { "table": "enemies" },
                "skills": { "table": "skills" }
            },
            "activities": [
                { "id": "maps", "type": "map", "enabled": true, "config": { "mapsDir": "maps" } },
                { "id": "scripts", "type": "script", "enabled": true, "config": { "scriptsDir": "maps", "extension": ".scene" } },
                { "id": "data", "type": "data", "enabled": true, "config": {
                    "tables": [
                        { "id": "party", "label": "Party", "dir": "party", "fields": [] },
                        { "id": "enemies", "label": "Enemies", "dir": "enemies", "fields": [] },
                        { "id": "skills", "label": "Skills", "dir": "skills", "fields": [] }
                    ]
                } }
            ]
        }))
        .unwrap(),
    );
    files.insert("data/maps/Town/tileset.png".into(), flat_tileset_png());
    files.insert("data/maps/Quiet/tileset.png".into(), flat_tileset_png());
    files.insert(
        "data/maps/Town/map.tmx.json".into(),
        simple_tmx(6, 6, Some("music/town"), false),
    );
    files.insert(
        "data/maps/Quiet/map.tmx.json".into(),
        simple_tmx(6, 6, None, false),
    );
    files.insert(
        "data/maps/Town/objects.json".into(),
        serde_json::to_vec(&serde_json::json!({
            "npcs": [{ "id": 1, "name": "Duelist", "x": 3, "y": 4, "facing": "up", "talk": "duel" }]
        }))
        .unwrap(),
    );
    files.insert(
        "data/maps/Town/script.scene".into(),
        br#"game_scene Town {
  @storyline("duel") {
    @trigger(map = "Town", npc = 1)
    startBattle("slime")
  }
}
"#
        .to_vec(),
    );
    files.insert("data/audio/music/town.wav".into(), tiny_wav(440.0));
    files.insert("data/audio/music/battle.wav".into(), tiny_wav(660.0));
    files.insert(
        "data/party/aria.json".into(),
        serde_json::to_vec(&serde_json::json!({
            "id": "aria",
            "name": "Aria",
            "level": 5,
            "hp": 80,
            "mp": 25,
            "attack": 18,
            "defense": 10,
            "speed": 14,
            "skills": ["slash"],
            "learnset": [{ "level": 3, "skill": "flame_burst" }, { "level": 8, "skill": "meteor" }]
        }))
        .unwrap(),
    );
    files.insert(
        "data/enemies/slime.json".into(),
        serde_json::to_vec(&serde_json::json!({
            "id": "slime",
            "name": "Slime",
            "hp": 50,
            "attack": 6,
            "defense": 4,
            "speed": 5,
            "skills": ["slash"]
        }))
        .unwrap(),
    );
    files.insert(
        "data/skills/slash.json".into(),
        serde_json::to_vec(&serde_json::json!({ "id": "slash", "name": "Slash", "power": 15 }))
            .unwrap(),
    );
    files.insert(
        "data/skills/flame_burst.json".into(),
        serde_json::to_vec(
            &serde_json::json!({ "id": "flame_burst", "name": "Flame Burst", "power": 30 }),
        )
        .unwrap(),
    );
    files.insert(
        "data/skills/meteor.json".into(),
        serde_json::to_vec(&serde_json::json!({ "id": "meteor", "name": "Meteor", "power": 90 }))
            .unwrap(),
    );

    let loaded = LoadedProject::load_with_files(Arc::new(MemoryFiles::new(files))).unwrap();
    let mut game = RunnerGame::new(
        loaded,
        RunnerOptions {
            lang: "en".into(),
            headless: true,
            pcm_audio: true,
            fresh: true,
            external_saves: true,
            ..RunnerOptions::default()
        },
    )
    .unwrap();
    step_frame(&mut game, 0);

    // 1. Open Start -> Party: without `battle.levels`, Aria (`"level": 5`) MUST list
    //    `Flame Burst` (level-3 learnset) and NOT `Meteor` (level-8 learnset), matching battle!
    press_btn(&mut game, GbButton::Start);
    press_btn(&mut game, GbButton::A); // Open `MenuView::Party`
    let party_lines = game.menu_lines().expect("Party view open");
    let joined = party_lines.join("\n");
    assert!(
        joined.contains("Slash") && joined.contains("Flame Burst") && !joined.contains("Meteor"),
        "MenuView::Party without battle.levels must unlock level-3 learnset skill for level-5 hero, got:\n{joined}"
    );
    press_btn(&mut game, GbButton::B); // Party -> Root
    press_btn(&mut game, GbButton::B); // Root -> Overworld

    let town_save = game.export_save().expect("stable overworld save");
    let mut quiet_save_val: serde_json::Value = serde_json::from_str(&town_save).unwrap();
    quiet_save_val["map"] = serde_json::Value::String("Quiet".into());
    let quiet_save = serde_json::to_string(&quiet_save_val).unwrap();

    // 2. Verify Town modern BGM is playing (1 active voice, 0 suspended).
    assert_eq!(game.audio().current_music_id(), Some("music/town"));
    assert_eq!(game.audio().suspended_bgm_depth(), 0);
    assert_eq!(game.audio().modern_active_voices(), 1);

    // Talk to duelist (at (3,4); player spawned at (3,3) facing down) -> starts battle!
    // Map BGM is paused onto `bgm_stack` (1 paused voice + 1 active battle voice = 2 voices).
    for _ in 0..3 {
        // Trigger three mid-battle save imports in a row to verify zero accumulation!
        press_btn(&mut game, GbButton::A);
        for _ in 0..5 {
            step_frame(&mut game, 0);
        }
        assert!(game.battle().is_some(), "expected battle to be active");
        assert_eq!(game.audio().current_music_id(), Some("music/battle"));
        assert_eq!(game.audio().suspended_bgm_depth(), 1);
        assert_eq!(game.audio().modern_active_voices(), 2);

        // Import onto Town (`music/town`): suspended paused voice is dropped and Town plays (1 voice, 0 stack).
        assert!(game.import_save(&town_save));
        assert!(game.battle().is_none());
        assert_eq!(game.audio().current_music_id(), Some("music/town"));
        assert_eq!(game.audio().suspended_bgm_depth(), 0);
        assert_eq!(
            game.audio().modern_active_voices(),
            1,
            "mid-battle import_save onto scored map must release detached paused BGM voice"
        );
    }

    // Start battle one more time and import onto unscored `Quiet`: 0 active voices, 0 stack!
    press_btn(&mut game, GbButton::A);
    for _ in 0..5 {
        step_frame(&mut game, 0);
    }
    assert!(game.battle().is_some());
    assert_eq!(game.audio().modern_active_voices(), 2);
    assert!(game.import_save(&quiet_save));
    assert_eq!(game.audio().current_music_id(), None);
    assert_eq!(game.audio().suspended_bgm_depth(), 0);
    assert_eq!(
        game.audio().modern_active_voices(),
        0,
        "mid-battle import_save onto unscored map must stop both battle and suspended voices"
    );
}

#[test]
fn round19_storyline_after_chains_and_above_player_single_layer_additive_blend() {
    // 1. Storyline-name `after` prerequisites (with NO manual `setFlag`) across
    //    `on_enter`, multi-stage NPC conversations, `coords`, AND save/reload,
    //    PLUS single-layer above-player (`z = "above"` / `level = 1`) Additive blend!
    let mut files = HashMap::new();
    files.insert(
        ".dotzuki-editor.json".into(),
        serde_json::to_vec(&serde_json::json!({
            "name": "Round19Parity",
            "dataRoot": "./data",
            "activities": [
                { "id": "maps", "type": "map", "enabled": true, "config": { "mapsDir": "maps" } },
                { "id": "scripts", "type": "script", "enabled": true, "config": { "scriptsDir": "maps", "extension": ".scene" } }
            ],
            "game": { "entryMap": "Lab", "screenWidth": 128, "screenHeight": 96 }
        }))
        .unwrap(),
    );
    // 2-tile 16×32 tileset:
    // GID 1 (tile 0): dark blue ground (20, 40, 80)
    // GID 2 (tile 1): warm red-gold light (100, 50, 0)
    files.insert(
        "data/maps/Lab/tileset.png".into(),
        png_bytes(16, 32, |_x, y| {
            if y < 16 {
                [20, 40, 80, 255]
            } else {
                [100, 50, 0, 255]
            }
        }),
    );
    let mut sun_data = vec![0u32; 8 * 6];
    sun_data[0] = 2; // Tile (0,0) has GID 2 (light); tile (1,0) is empty (GID 0)
    let lab_tmx = serde_json::json!({
        "width": 8,
        "height": 6,
        "tilewidth": 16,
        "tileheight": 16,
        "layers": [
            {
                "name": "Ground",
                "type": "tilelayer",
                "width": 8,
                "height": 6,
                "visible": true,
                "data": vec![1u32; 8 * 6]
            },
            {
                "name": "Sunbeams",
                "type": "tilelayer",
                "width": 8,
                "height": 6,
                "visible": true,
                "opacity": 1.0,
                "properties": [
                    { "name": "level", "type": "int", "value": 1 },
                    { "name": "blend", "type": "string", "value": "additive" }
                ],
                "data": sun_data
            }
        ],
        "tilesets": [{ "firstgid": 1, "name": "tileset", "tilewidth": 16, "tileheight": 16, "tilecount": 2, "columns": 1 }]
    });
    files.insert(
        "data/maps/Lab/map.tmx.json".into(),
        serde_json::to_vec(&lab_tmx).unwrap(),
    );
    files.insert(
        "data/maps/Lab/objects.json".into(),
        serde_json::to_vec(&serde_json::json!({
            "npcs": [{ "id": 1, "name": "Prof", "x": 4, "y": 4, "facing": "up" }]
        }))
        .unwrap(),
    );
    files.insert(
        "data/maps/Lab/script.scene".into(),
        br#"game_scene Lab {
  @storyline("intro_followup") {
    @trigger(map = "Lab", on_enter = true, after = "intro")
    setVar("enterOrder", getStrVar("enterOrder") + "->followup")
  }
  @storyline("intro") {
    @trigger(map = "Lab", on_enter = true)
    setVar("enterOrder", "intro")
  }
  @storyline("prof_ask") {
    @trigger(map = "Lab", npc = "Prof")
    @speaker("Prof") { "Stage 1" }
  }
  @storyline("prof_return") {
    @trigger(map = "Lab", npc = "Prof", after = "prof_ask")
    @speaker("Prof") { "Stage 2" }
  }
  @storyline("prof_epilogue") {
    @trigger(map = "Lab", npc = "Prof", after = "prof_return")
    @speaker("Prof") { "Stage 3" }
  }
  @storyline("exit_guard") {
    @trigger(map = "Lab", coords = [[3, 3]], after = "prof_return")
    @speaker("Prof") { "Coord unlocked!" }
  }
}
"#
        .to_vec(),
    );

    let proj = LoadedProject::load_with_files(Arc::new(MemoryFiles::new(files))).unwrap();
    let mut game = RunnerGame::new(
        proj,
        RunnerOptions {
            lang: "en".into(),
            headless: true,
            fresh: true,
            external_saves: true,
            ..RunnerOptions::default()
        },
    )
    .unwrap();
    step_frame(&mut game, 0);

    // 1. `intro` completed on entry and unlocked `intro_followup` via `after = "intro"` (no setFlag)!
    assert_eq!(
        game.var("enterOrder").and_then(|v| v.as_text()),
        Some("intro->followup")
    );

    // 2. Above-player single-layer (`level = 1`) Additive blend adds (100, 50, 0) onto
    //    underlying ground (20, 40, 80) -> (120, 90, 80) at tile (0,0), while leaving
    //    unlit tile (1,0) at (20, 40, 80)!
    let mut fb = FrameBuffer::new(RenderConfig::new(128, 96), Rgba::BLACK);
    game.draw(&mut fb);
    assert_eq!(fb.get_pixel(2, 2), Some(Rgba::rgb(120, 90, 80)));
    assert_eq!(fb.get_pixel(18, 2), Some(Rgba::rgb(20, 40, 80)));

    // 3. Before `prof_return` completes, stepping left onto coord (3, 3) does NOT fire `exit_guard`.
    //    (Player spawned on 8x6 at (4, 3) facing down; Prof is at (4, 4)).
    step_frame(&mut game, GbButton::Left.bit_mask());
    for _ in 0..8 {
        step_frame(&mut game, 0);
    }
    assert_eq!(game.dialogue_text(), None);
    // Walk 1 tile right back to (4, 3) and face down toward Prof at (4, 4).
    step_frame(&mut game, GbButton::Right.bit_mask());
    for _ in 0..8 {
        step_frame(&mut game, 0);
    }
    press_btn(&mut game, GbButton::Down);

    // 4. Talk #1 to Prof -> "Stage 1" (`prof_ask`); Talk #2 -> "Stage 2" (`prof_return`);
    //    export & re-import save -> Talk #3 -> "Stage 3" (`prof_epilogue`)!
    press_btn(&mut game, GbButton::A);
    assert_eq!(game.dialogue_text(), Some("Prof: Stage 1"));
    dismiss_all_text(&mut game);

    press_btn(&mut game, GbButton::A);
    assert_eq!(game.dialogue_text(), Some("Prof: Stage 2"));
    dismiss_all_text(&mut game);

    let snap = game.export_save().expect("save exported");
    assert!(
        snap.contains("completedStorylines"),
        "expected completedStorylines in save JSON: {snap}"
    );
    assert!(game.import_save(&snap));

    press_btn(&mut game, GbButton::A);
    assert_eq!(game.dialogue_text(), Some("Prof: Stage 3"));
    dismiss_all_text(&mut game);

    // 5. Now stepping 1 tile left onto (3, 3) triggers `exit_guard` (`after = "prof_return"`)!
    step_frame(&mut game, GbButton::Left.bit_mask());
    for _ in 0..8 {
        step_frame(&mut game, 0);
    }
    assert_eq!(game.dialogue_text(), Some("Prof: Coord unlocked!"));
}

#[cfg(feature = "script-boa")]
#[test]
fn round20_failed_storyline_blocks_after_on_enter_depth_oversized_party_scroll_and_touch_title_note(
) {
    let tmp = TestDir::new("round20-regressions");
    let save_path = tmp.path().join(".dotzuki-save.json");
    let mut files = HashMap::new();
    files.insert(
        ".dotzuki-editor.json".into(),
        serde_json::to_vec(&serde_json::json!({
            "name": "Round20Parity",
            "dataRoot": "./data",
            "activities": [
                { "id": "maps", "type": "map", "enabled": true, "config": { "mapsDir": "maps" } },
                { "id": "scripts", "type": "script", "enabled": true, "config": { "scriptsDir": "maps", "extension": ".scene" } },
                { "id": "data", "type": "data", "enabled": true, "config": {
                    "tables": [
                        { "id": "heroes", "dir": "heroes", "fields": [] },
                        { "id": "monsters", "dir": "monsters", "fields": [] },
                        { "id": "items", "dir": "items", "fields": [] },
                        { "id": "spells", "dir": "spells", "fields": [] }
                    ]
                } }
            ],
            "game": { "entryMap": "Town", "titleScreen": true, "screenWidth": 128, "screenHeight": 96 },
            "battle": {
                "party": { "table": "heroes", "starting": ["aria", "bryn"] },
                "enemies": { "table": "monsters" },
                "items": { "table": "items", "starting": { "iron_sword": 1 } },
                "skills": { "table": "spells" },
                "levels": { "growth": 0.1 }
            }
        }))
        .unwrap(),
    );
    for m in ["Town", "Annex"] {
        files.insert(
            format!("data/maps/{m}/map.tmx.json"),
            simple_tmx(6, 6, None, false),
        );
        files.insert(format!("data/maps/{m}/tileset.png"), flat_tileset_png());
    }
    files.insert(
        "data/maps/Town/objects.json".into(),
        serde_json::to_vec(&serde_json::json!({
            "npcs": [
                { "id": 2, "name": "JsBroken", "x": 2, "y": 3, "facing": "right" }
            ],
            "warps": [{ "x": 4, "y": 3, "dest_map": "Annex", "dest_x": 3, "dest_y": 3 }]
        }))
        .unwrap(),
    );
    files.insert(
        "data/maps/Annex/objects.json".into(),
        serde_json::to_vec(&serde_json::json!({
            "npcs": [
                { "id": 1, "name": "NativeBroken", "x": 3, "y": 4, "facing": "up" }
            ],
            "warps": [{ "x": 4, "y": 3, "dest_map": "Town", "dest_x": 3, "dest_y": 3 }]
        }))
        .unwrap(),
    );
    // `Annex/script.scene` has NO `@run`, so it executes on `SceneVm::Native`!
    // `badDelay` is a string variable, so `delay(badDelay)` after `@speaker`
    // triggers a genuine runtime `Interpreter::signal_done` `Err(...)`!
    files.insert(
        "data/maps/Annex/script.scene".into(),
        br#"game_scene Annex {
  @variables {
    badDelay = "not_an_integer"
  }
  @storyline("broken_native") {
    @trigger(map = "Annex", npc = "NativeBroken")
    @speaker("NPC") { "Native pre" }
    delay(badDelay)
  }
  @storyline("unlocked_after_native") {
    @trigger(map = "Annex", npc = "NativeBroken", after = "broken_native")
    @speaker("NPC") { "BUG: native error unlocked after!" }
  }
}
"#
        .to_vec(),
    );
    // `Town/script.scene` has `@run`, so it executes on `SceneVm::Boa`!
    files.insert(
        "data/maps/Town/script.scene".into(),
        br#"game_scene Town {
  @storyline("visit_base") {
    @trigger(map = "Town", on_enter = true)
    setVar("visitOrder", getStrVar("visitOrder") + "|base")
  }
  @storyline("visit_successor") {
    @trigger(map = "Town", on_enter = true, after = "visit_base")
    setVar("visitOrder", getStrVar("visitOrder") + "|succ")
  }
  @storyline("broken_js") {
    @trigger(map = "Town", npc = "JsBroken")
    @speaker("NPC") { "JS pre" }
    @run {
      throw new Error("boom after await");
    }
  }
  @storyline("unlocked_after_js") {
    @trigger(map = "Town", npc = "JsBroken", after = "broken_js")
    @speaker("NPC") { "BUG: JS error unlocked after!" }
  }
}
"#
        .to_vec(),
    );
    files.insert(
        "data/heroes/aria.json".into(),
        br#"{"id":"aria","name":"Aria","hp":60,"mp":20,"attack":12,"defense":10,"speed":14,"skills":["slash"]}"#.to_vec(),
    );
    files.insert(
        "data/heroes/bryn.json".into(),
        br#"{"id":"bryn","name":"Bryn","hp":80,"mp":10,"attack":15,"defense":12,"speed":11,"skills":["flame"]}"#.to_vec(),
    );
    files.insert(
        "data/monsters/slime.json".into(),
        br#"{"id":"slime","name":"Slime","hp":20,"attack":5,"defense":5,"speed":5}"#.to_vec(),
    );
    files.insert(
        "data/items/iron_sword.json".into(),
        br#"{"id":"iron_sword","name":"Iron Sword","equipSlot":"weapon","atkBonus":5}"#.to_vec(),
    );
    files.insert(
        "data/spells/slash.json".into(),
        br#"{"id":"slash","name":"Slash","power":15}"#.to_vec(),
    );
    files.insert(
        "data/spells/flame.json".into(),
        br#"{"id":"flame","name":"Flame","power":25}"#.to_vec(),
    );

    // 1. Write a valid save to Slot 1 so `Continue` appears on Title Screen, boot with
    //    `enable_touch_panel()`, then corrupt Slot 1 on disk BEFORE tapping `Continue -> Slot 1`
    //    so `load_from_slot(0)` fails and sets `state.note`!
    let valid_slot0 = dotzuki_runner::GameSave {
        version: dotzuki_runner::save::SAVE_VERSION,
        map: Some("Town".into()),
        player: dotzuki_runner::save::PlayerSave {
            x: 3,
            y: 3,
            facing: "down".into(),
            level: 0,
        },
        heal_point: None,
        flags: HashMap::new(),
        lang: Some("en".into()),
        party: None,
        inventory: None,
        money: Some(100),
        party_roster: None,
        object_states: HashMap::new(),
        vars: HashMap::new(),
        mounted_ui: Vec::new(),
        completed_storylines: Default::default(),
        play_time_secs: 5,
        scripted_weather: None,
        scripted_ambient_tint: None,
        active_weather: None,
        active_ambient_tint: None,
        npc_states: Vec::new(),
    };
    valid_slot0.write_slot(&save_path, 0).unwrap();

    let mem: Arc<dyn dotzuki_runner::ProjectFiles> = Arc::new(MemoryFiles::new(files));
    let mut touch_game = RunnerGame::new(
        LoadedProject::load_with_files(Arc::clone(&mem)).unwrap(),
        RunnerOptions {
            lang: "en".into(),
            headless: true,
            save_file: Some(save_path.clone()),
            ..RunnerOptions::default()
        },
    )
    .unwrap();
    touch_game.enable_touch_panel();
    let p0: serde_json::Value =
        serde_json::from_str(touch_game.touch_panel(0).expect("initial title panel")).unwrap();
    let rev0 = p0["revision"].as_u64().unwrap() as u32;
    assert_eq!(p0["panel"]["kind"], "title");
    assert_eq!(p0["panel"]["rows"][1], "Continue");

    // Tap `Continue` (row 1) -> enters `ContinueSlots`
    assert!(touch_game.panel_action(rev0, 1));
    step_frame(&mut touch_game, 0);
    let p1: serde_json::Value =
        serde_json::from_str(touch_game.touch_panel(rev0).expect("continue slots panel")).unwrap();
    let rev1 = p1["revision"].as_u64().unwrap() as u32;

    // Remove slot 0 on disk right before tapping Slot 1 so `load_from_slot(0)` fails and sets `state.note`!
    let _ = fs::remove_file(&save_path);
    assert!(touch_game.panel_action(rev1, 0));
    step_frame(&mut touch_game, 0);
    let p_note: serde_json::Value = serde_json::from_str(
        touch_game
            .touch_panel(rev1)
            .expect("title error note panel"),
    )
    .unwrap();
    let rev_note = p_note["revision"].as_u64().unwrap() as u32;
    assert_eq!(p_note["panel"]["kind"], "title");
    assert_eq!(p_note["panel"]["advance"], true);
    assert_eq!(p_note["panel"]["rows"], serde_json::json!([]));
    assert!(
        p_note["panel"]["text"]
            .as_str()
            .unwrap_or("")
            .contains("empty or unavailable"),
        "expected advanceable error note in touch panel, got: {p_note}"
    );
    // Advancing (`action = -1`) dismisses the note and restores the slot list!
    assert!(touch_game.panel_action(rev_note, -1));
    step_frame(&mut touch_game, 0);
    let p_after_note: serde_json::Value = serde_json::from_str(
        touch_game
            .touch_panel(rev_note)
            .expect("restored slots panel"),
    )
    .unwrap();
    assert_eq!(p_after_note["panel"]["advance"], false);
    assert_eq!(p_after_note["panel"]["rows"].as_array().unwrap().len(), 3);

    // 2. Boot a clean overworld game (`128x96`, `fresh: true`) to test:
    //    - `on_enter` `after`-chain depth ordering on re-entry
    //    - failed storylines (native & Boa) NOT unlocking `after`
    //    - oversized 5-row Party member scrolling at 96px height (`max_rows = 4`)
    let mut game = RunnerGame::new(
        LoadedProject::load_with_files(mem).unwrap(),
        RunnerOptions {
            lang: "en".into(),
            headless: true,
            fresh: true,
            external_saves: true,
            ..RunnerOptions::default()
        },
    )
    .unwrap();
    // Title Screen -> New Game
    press_btn(&mut game, GbButton::A);
    step_frame(&mut game, 0);
    // First entry onto Town: `visit_base` ran first, then unlocked `visit_successor`!
    assert_eq!(
        game.var("visitOrder").and_then(|v| v.as_text()),
        Some("|base|succ")
    );

    // Step right onto warp (4, 3) -> Annex, then step right onto warp (4, 3) -> back to Town!
    // On re-entry, `visit_base` is ALREADY completed, so `visit_successor` (depth 1 > depth 0)
    // MUST run BEFORE `visit_base` at equal priority (`|base|succ|succ|base`)!
    step_frame(&mut game, GbButton::Right.bit_mask());
    for _ in 0..32 {
        step_frame(&mut game, 0);
    }
    assert_eq!(game.current_map_id(), Some("Annex"));

    // 3a. On `Annex` (pure `SceneVm::Native`), talk twice to `NativeBroken` at (3, 4):
    //     `delay(badDelay)` fails after the first `@speaker`, so `unlocked_after_native` stays locked!
    press_btn(&mut game, GbButton::Down);
    press_btn(&mut game, GbButton::A);
    assert_eq!(game.dialogue_text(), Some("NPC: Native pre"));
    dismiss_all_text(&mut game);
    press_btn(&mut game, GbButton::A);
    assert_eq!(
        game.dialogue_text(),
        Some("NPC: Native pre"),
        "failed native storyline must NOT unlock dependent `after` storyline"
    );
    dismiss_all_text(&mut game);

    // Step right onto warp (4, 3) -> back to Town!
    // On re-entry, `visit_base` is ALREADY completed, so `visit_successor` (depth 1 > depth 0)
    // MUST run BEFORE `visit_base` at equal priority (`|base|succ|succ|base`)!
    step_frame(&mut game, GbButton::Right.bit_mask());
    for _ in 0..32 {
        step_frame(&mut game, 0);
    }
    assert_eq!(game.current_map_id(), Some("Town"));
    assert_eq!(
        game.var("visitOrder").and_then(|v| v.as_text()),
        Some("|base|succ|succ|base"),
        "re-entry on_enter sort must order deeper after-chain successors first at equal priority"
    );

    // 3b. On `Town` (`SceneVm::Boa`), face Left toward `JsBroken` at (2, 3) and test post-await throw!
    press_btn(&mut game, GbButton::Left);
    press_btn(&mut game, GbButton::A);
    assert_eq!(game.dialogue_text(), Some("NPC: JS pre"));
    dismiss_all_text(&mut game);
    press_btn(&mut game, GbButton::A);
    assert_eq!(
        game.dialogue_text(),
        Some("NPC: JS pre"),
        "failed Boa async storyline must NOT unlock dependent `after` storyline"
    );
    dismiss_all_text(&mut game);

    // 4. Equip `iron_sword` on Aria on a `128x96` screen (`party_panel_max_rows == 4`):
    //    every wrapped detail line MUST fit within the compact 128px panel's usable width
    //    (`<= 86` px for headers, `<= 82` px for indented lines), and scrolling `Down`
    //    reveals Aria's wrapped MP, SPD, EQ, and `Slash` lines before advancing to Bryn!
    assert!(game.equip_item("aria", "iron_sword"));
    press_btn(&mut game, GbButton::Start);
    press_btn(&mut game, GbButton::A); // Open `MenuView::Party`

    let all_party_lines = game.menu_lines().unwrap();
    for (idx, line) in all_party_lines.iter().enumerate() {
        let w = dotzuki_renderer::embedded_font::measure_text(line);
        assert!(
            w <= 86,
            "128px Party view line #{idx} ('{line}') measured {w}px, exceeding 86px usable panel width"
        );
    }

    let vis0 = game.visible_menu_lines().unwrap();
    assert_eq!(vis0.len(), 4);
    assert!(
        vis0[0].starts_with("Aria Lv 1") && !vis0.iter().any(|l| l.contains("Slash")),
        "initial 4-row window shows Aria's top wrapped rows without Skills row yet: {vis0:?}"
    );
    // Scroll Down line-by-line within Aria until `Slash` reaches the bottom of the 4-row window!
    let mut aria_down_steps = 0usize;
    let mut saw_mp = vis0.iter().any(|l| l.contains("MP"));
    let mut saw_spd = vis0.iter().any(|l| l.contains("SPD"));
    let mut saw_eq = vis0.iter().any(|l| l.contains("Iron Sword"));
    loop {
        press_btn(&mut game, GbButton::Down);
        aria_down_steps += 1;
        let vis = game.visible_menu_lines().unwrap();
        assert!(
            !vis.iter().any(|l| l.starts_with("Bryn")),
            "scrolling within Aria must not jump to Bryn before Aria's last line (`Slash`): {vis:?}"
        );
        saw_mp |= vis.iter().any(|l| l.contains("MP"));
        saw_spd |= vis.iter().any(|l| l.contains("SPD"));
        saw_eq |= vis.iter().any(|l| l.contains("Iron Sword"));
        if vis.iter().any(|l| l.contains("Slash")) {
            break;
        }
        assert!(
            aria_down_steps < 16,
            "unexpectedly many scroll steps for Aria"
        );
    }
    assert!(
        saw_mp && saw_spd && saw_eq,
        "all wrapped stats/equipment lines must be reachable via vertical scroll (mp={saw_mp}, spd={saw_spd}, eq={saw_eq})"
    );
    // Next `Down` after Aria's bottom line advances selection to Bryn!
    press_btn(&mut game, GbButton::Down);
    let vis_bryn = game.visible_menu_lines().unwrap();
    assert!(
        vis_bryn[0].starts_with("Bryn Lv 1"),
        "Down past Aria's final wrapped row must advance selection to Bryn's header: {vis_bryn:?}"
    );
    // `Up` from Bryn returns to Aria's bottom window (`Slash`), and `aria_down_steps` more `Up`s return to Aria's header!
    press_btn(&mut game, GbButton::Up);
    let vis_up_bottom = game.visible_menu_lines().unwrap();
    assert!(vis_up_bottom.iter().any(|l| l.contains("Slash")));
    for _ in 0..aria_down_steps {
        press_btn(&mut game, GbButton::Up);
    }
    let vis_up_top = game.visible_menu_lines().unwrap();
    assert!(vis_up_top[0].starts_with("Aria Lv 1"));
}

#[test]
fn title_new_game_boot_failure_preserves_title_and_continue_save() {
    // Project whose `entryMap` ("MissingStart") does NOT exist, while `"Town"`
    // DOES exist and holds a valid external save staged behind `Continue`!
    let mut files = build_wild_test_files();
    files.insert(
        ".dotzuki-editor.json".into(),
        serde_json::to_vec(&serde_json::json!({
            "name": "BrokenEntryGuard",
            "dataRoot": "./data",
            "activities": [
                { "id": "maps", "type": "map", "enabled": true, "config": { "mapsDir": "maps" } },
                { "id": "scripts", "type": "script", "enabled": true, "config": { "scriptsDir": "scenes", "extension": ".scene" } }
            ],
            "game": {
                "entryMap": "MissingStart",
                "titleScreen": true
            }
        }))
        .unwrap(),
    );
    files.insert(
        "data/scenes/Main.scene".into(),
        br#"game_scene Main {
  @storyline("main") {
    @say("") { "Town loaded" }
  }
}
"#
        .to_vec(),
    );

    let mem: Arc<dyn dotzuki_runner::ProjectFiles> = Arc::new(MemoryFiles::new(files));
    let proj = LoadedProject::load_with_files(mem).unwrap();
    let mut game = RunnerGame::new(
        proj,
        RunnerOptions {
            headless: true,
            external_saves: true,
            ..RunnerOptions::default()
        },
    )
    .unwrap();
    game.enable_touch_panel();
    assert!(game.in_title_screen());

    let valid_save = serde_json::json!({
        "version": 3,
        "map": "Town",
        "player": { "x": 3, "y": 3, "facing": "down" },
        "flags": { "HAS_PROGRESS": true }
    })
    .to_string();
    assert!(game.boot_external_save(&valid_save));
    assert!(game.in_title_screen());
    assert_eq!(game.export_save(), None);

    // Move cursor Up from `Continue` (1) to `New Game` (0), press A -> ConfirmOverwrite,
    // move Down to `Overwrite` (1), and press A to confirm New Game!
    press_btn(&mut game, GbButton::Up);
    press_btn(&mut game, GbButton::A);
    press_btn(&mut game, GbButton::Down);
    press_btn(&mut game, GbButton::A);

    // Because `MissingStart` failed to load:
    // 1. Title Screen MUST stay active (not `Mode::Idle`), so `export_save()` is `None`
    //    and periodic host persistence cannot clobber the valid save!
    assert!(
        game.in_title_screen(),
        "failed New Game boot must keep Title Screen active"
    );
    assert_eq!(
        game.export_save(),
        None,
        "failed New Game boot must never expose a map-less export_save() snapshot"
    );
    let p_note: serde_json::Value =
        serde_json::from_str(game.touch_panel(0).expect("title error note panel")).unwrap();
    assert_eq!(p_note["panel"]["advance"], true);
    assert!(
        p_note["panel"]["text"]
            .as_str()
            .unwrap_or("")
            .contains("Cannot start new game"),
        "expected advanceable error note on Title Screen, got: {p_note}"
    );

    // 2. Dismiss the error note (`A`), then press `A` on `Continue` — the staged
    //    external save MUST still be intact and resume onto `"Town"` with `HAS_PROGRESS`!
    press_btn(&mut game, GbButton::A);
    assert!(game.in_title_screen());
    press_btn(&mut game, GbButton::A);
    assert!(!game.in_title_screen());
    assert_eq!(game.current_map_id(), Some("Town"));
    assert!(game.flag("HAS_PROGRESS"));
}

#[test]
fn explicit_level_one_recruitment_override_survives_menu_battle_and_save_reload() {
    // Project WITHOUT `battle.levels`, where `"veteran"` is authored at `"level": 5`
    // with a Lv5 learnset skill `"mega-blast"`, but recruited via `joinParty("veteran", 1)`.
    let mut files = build_wild_test_files();
    files.insert(
        ".dotzuki-editor.json".into(),
        serde_json::to_vec(&serde_json::json!({
            "name": "LevelOneOverride",
            "dataRoot": "./data",
            "activities": [
                { "id": "maps", "type": "map", "enabled": true, "config": { "mapsDir": "maps" } },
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
            "game": { "entryMap": "Town" },
            "battle": {
                "party": { "table": "party", "starting": ["aria"] },
                "enemies": { "table": "enemies" },
                "skills": { "table": "skills", "field": "skills" },
                "stats": { "hp": "hp", "attack": "atk", "defense": "def", "speed": "spd" },
                "resource": "mp"
            }
        }))
        .unwrap(),
    );
    files.insert(
        "data/skills/slash.json".into(),
        br#"{"id":"slash","name":"Slash","power":40,"accuracy":100}"#.to_vec(),
    );
    files.insert(
        "data/skills/mega-blast.json".into(),
        br#"{"id":"mega-blast","name":"Mega Blast","power":120,"accuracy":100}"#.to_vec(),
    );
    files.insert(
        "data/party/aria.json".into(),
        br#"{"id":"aria","name":"Aria","hp":50,"mp":10,"atk":30,"def":12,"spd":20,"level":1,"skills":["slash"]}"#.to_vec(),
    );
    files.insert(
        "data/party/veteran.json".into(),
        br#"{"id":"veteran","name":"Veteran","hp":60,"mp":15,"atk":35,"def":15,"spd":18,"level":5,"skills":["slash"],"learnset":[{"level":5,"skill":"mega-blast"}]}"#.to_vec(),
    );
    files.insert(
        "data/enemies/slime.json".into(),
        br#"{"id":"slime","name":"Slime","hp":10,"mp":0,"atk":4,"def":2,"spd":3}"#.to_vec(),
    );
    files.insert(
        "data/scenes/Main.scene".into(),
        br#"game_scene Main {
  @storyline("recruit_lv1") {
    @trigger(map="Town", npc="Recruiter")
    joinParty("veteran", 1)
    startBattle("slime")
  }
}
"#
        .to_vec(),
    );
    files.insert(
        "data/maps/Town/objects.json".into(),
        serde_json::to_vec(&serde_json::json!({
            "npcs": [{ "id": 1, "name": "Recruiter", "x": 3, "y": 2 }]
        }))
        .unwrap(),
    );

    let mem: Arc<dyn dotzuki_runner::ProjectFiles> = Arc::new(MemoryFiles::new(files));
    let proj = LoadedProject::load_with_files(Arc::clone(&mem)).unwrap();
    let mut game = RunnerGame::new(
        proj,
        RunnerOptions {
            headless: true,
            external_saves: true,
            ..RunnerOptions::default()
        },
    )
    .unwrap();

    // Face Up toward Recruiter at (3, 2) and press A -> recruits Veteran at Lv 1 & runs battle!
    press_btn(&mut game, GbButton::Up);
    press_btn(&mut game, GbButton::A);
    assert!(game.battle().is_some());
    for _ in 0..80 {
        if game.battle().is_none() {
            break;
        }
        press_btn(&mut game, GbButton::A);
    }
    assert!(game.battle().is_none());

    // Open `MenuView::Party` and verify Veteran stayed Lv 1 (NOT reverted to Lv 5 / Mega Blast)!
    assert_eq!(
        game.party_state()
            .and_then(|s| s.iter().find(|m| m.id == "veteran"))
            .map(|m| (m.level, m.level_explicit)),
        Some((1, true))
    );
    press_btn(&mut game, GbButton::Start);
    press_btn(&mut game, GbButton::A);
    let lines_before_save = game.menu_lines().unwrap();
    assert!(
        lines_before_save
            .iter()
            .any(|l| l.starts_with("Veteran HP 60/60")),
        "Veteran must appear in MenuView::Party, got: {lines_before_save:?}"
    );
    assert!(
        !lines_before_save.iter().any(|l| l.contains("Mega Blast")),
        "Lv 5 learnset skill Mega Blast must NOT unlock for Lv 1 Veteran: {lines_before_save:?}"
    );
    press_btn(&mut game, GbButton::B);
    press_btn(&mut game, GbButton::B);

    // Export save, reload into a fresh RunnerGame, and verify Lv 1 persists across save/reload AND a second battle!
    let saved_json = game.export_save().expect("stable overworld save");
    assert!(
        saved_json.contains("\"level\": 1") || saved_json.contains("\"level\":1"),
        "explicit Lv 1 recruitment override must serialize `level: 1` in save JSON: {saved_json}"
    );
    let proj2 = LoadedProject::load_with_files(Arc::clone(&mem)).unwrap();
    let mut game2 = RunnerGame::new(
        proj2,
        RunnerOptions {
            headless: true,
            external_saves: true,
            ..RunnerOptions::default()
        },
    )
    .unwrap();
    assert!(game2.import_save(&saved_json));
    press_btn(&mut game2, GbButton::Start);
    press_btn(&mut game2, GbButton::A);
    let lines_after_reload = game2.menu_lines().unwrap();
    assert!(
        lines_after_reload
            .iter()
            .any(|l| l.starts_with("Veteran HP 60/60")),
        "Veteran must appear after save/reload: {lines_after_reload:?}"
    );
    assert!(
        !lines_after_reload.iter().any(|l| l.contains("Mega Blast")),
        "Lv 5 learnset skill Mega Blast must remain locked after reload: {lines_after_reload:?}"
    );
    press_btn(&mut game2, GbButton::B);
    press_btn(&mut game2, GbButton::B);
    // Enter a follow-up battle after reload and assert Veteran's live Combatant level is 1 (not 5)!
    press_btn(&mut game2, GbButton::Up);
    press_btn(&mut game2, GbButton::A);
    assert_eq!(
        game2
            .battle()
            .and_then(|b| b.party().iter().find(|c| c.id == "veteran"))
            .map(|c| c.level),
        Some(1),
        "reloaded Battle combatant for Veteran must remain Lv 1"
    );

    // Meanwhile, a legacy v2 save that OMITTED `"level"` for Veteran MUST still
    // resolve Veteran from `veteran.json` (`"level": 5` -> unlocks Mega Blast)!
    let legacy_v2_save = serde_json::json!({
        "version": 2,
        "map": "Town",
        "player": { "x": 3, "y": 3, "facing": "down" },
        "partyRoster": ["aria", "veteran"],
        "party": [
            { "id": "aria", "hp": 50, "mp": 10 },
            { "id": "veteran", "hp": 60, "mp": 15 }
        ]
    })
    .to_string();
    let proj3 = LoadedProject::load_with_files(mem).unwrap();
    let mut game3 = RunnerGame::new(
        proj3,
        RunnerOptions {
            headless: true,
            external_saves: true,
            ..RunnerOptions::default()
        },
    )
    .unwrap();
    assert!(game3.import_save(&legacy_v2_save));
    press_btn(&mut game3, GbButton::Start);
    press_btn(&mut game3, GbButton::A);
    let legacy_lines = game3.menu_lines().unwrap();
    assert!(
        legacy_lines
            .iter()
            .any(|l| l.starts_with("Veteran HP 60/60"))
            && legacy_lines.iter().any(|l| l.contains("Mega Blast")),
        "legacy save without `level` key must still resolve record level 5 + Mega Blast: {legacy_lines:?}"
    );
}

#[test]
fn native_save_slots_hide_continue_for_deleted_maps_while_retaining_overwrite_protection() {
    // Project with `titleScreen: true` and `"Town"`, where all 3 native save slots
    // on disk hold well-formed JSON pointing to a removed map `"RemovedCave"`.
    let tmp = TestDir::new("native-unusable-slots");
    let save_file = tmp.path().join(".dotzuki-save.json");
    let mut files = build_wild_test_files();
    files.insert(
        ".dotzuki-editor.json".into(),
        serde_json::to_vec(&serde_json::json!({
            "name": "NativeSlotMapValidation",
            "dataRoot": "./data",
            "activities": [
                { "id": "maps", "type": "map", "enabled": true, "config": { "mapsDir": "maps" } },
                { "id": "scripts", "type": "script", "enabled": true, "config": { "scriptsDir": "scenes", "extension": ".scene" } }
            ],
            "game": { "entryMap": "Town", "titleScreen": true }
        }))
        .unwrap(),
    );
    files.insert(
        "data/scenes/Main.scene".into(),
        br#"game_scene Main {
  @storyline("main") {
    @say("") { "Started" }
  }
}
"#
        .to_vec(),
    );

    for slot in 0..dotzuki_runner::save::SAVE_SLOTS {
        let stale = dotzuki_runner::GameSave {
            version: 3,
            map: Some("RemovedCave".into()),
            player: dotzuki_runner::PlayerSave {
                x: 1,
                y: 1,
                facing: "down".into(),
                level: 0,
            },
            heal_point: None,
            flags: HashMap::from([("STALE_SLOT".into(), true)]),
            lang: Some("en".into()),
            party: None,
            inventory: None,
            money: Some(50),
            party_roster: None,
            object_states: HashMap::new(),
            vars: HashMap::new(),
            mounted_ui: Vec::new(),
            completed_storylines: Default::default(),
            play_time_secs: 10,
            scripted_weather: None,
            scripted_ambient_tint: None,
            active_weather: None,
            active_ambient_tint: None,
            npc_states: Vec::new(),
        };
        stale.write_slot(&save_file, slot).unwrap();
    }

    let mem: Arc<dyn dotzuki_runner::ProjectFiles> = Arc::new(MemoryFiles::new(files));
    let proj = LoadedProject::load_with_files(mem).unwrap();
    let mut game = RunnerGame::new(
        proj,
        RunnerOptions {
            headless: true,
            write_saves: true,
            save_file: Some(save_file.clone()),
            ..RunnerOptions::default()
        },
    )
    .unwrap();
    game.enable_touch_panel();
    assert!(game.in_title_screen());

    // 1. Every slot must report `occupied == false` (since `RemovedCave` cannot load)
    //    AND `file_exists == true` (so on-disk files are not silently overwritten)!
    let slots = game.save_slots();
    assert!(slots.iter().all(|s| !s.occupied && s.file_exists));

    // 2. Title Screen root menu must NOT offer `Continue` (`["New Game", "Options"]`, cursor 0)!
    let p0: serde_json::Value =
        serde_json::from_str(game.touch_panel(0).expect("title root panel")).unwrap();
    assert_eq!(
        p0["panel"]["rows"],
        serde_json::json!(["New Game", "Options"])
    );
    assert_eq!(p0["panel"]["selected"], 0);

    // 3. Pressing `A` on `New Game` must STILL require explicit overwrite confirmation
    //    because all 3 slot files exist on disk!
    press_btn(&mut game, GbButton::A);
    assert!(
        game.in_title_screen(),
        "New Game must stop at overwrite slot picker when all 3 files exist on disk"
    );
    let p1: serde_json::Value =
        serde_json::from_str(game.touch_panel(0).expect("overwrite slots panel")).unwrap();
    assert!(
        p1["panel"]["rows"][0]
            .as_str()
            .unwrap_or("")
            .contains("incompatible save"),
        "expected incompatible save label, got: {p1}"
    );
}

#[cfg(feature = "script-boa")]
#[test]
fn dialogue_only_boa_throwing_entry_scene_fails_new_game_preflight_and_preserves_continue_save() {
    // Map-less dialogue-only project with `titleScreen: true` whose `Main.scene`
    // uses `@run` (`SceneVm::Boa`) and throws synchronously in `main`!
    let mut vn_files = HashMap::new();
    vn_files.insert(
        ".dotzuki-editor.json".into(),
        serde_json::to_vec(&serde_json::json!({
            "name": "BoaPreflightGuard",
            "dataRoot": "./data",
            "activities": [
                { "id": "scripts", "type": "script", "enabled": true, "config": { "scriptsDir": "scenes", "extension": ".scene" } }
            ],
            "game": {
                "titleScreen": true
            }
        }))
        .unwrap(),
    );
    vn_files.insert(
        "data/scenes/Main.scene".into(),
        br#"game_scene Main {
  @storyline("main") {
    @run {
      throw new Error("boom on startup");
    }
    @say("") { "Unreachable" }
  }
}
"#
        .to_vec(),
    );
    let mem: Arc<dyn dotzuki_runner::ProjectFiles> = Arc::new(MemoryFiles::new(vn_files));
    let proj = LoadedProject::load_with_files(mem).unwrap();
    let mut game = RunnerGame::new(
        proj,
        RunnerOptions {
            headless: true,
            external_saves: true,
            ..RunnerOptions::default()
        },
    )
    .unwrap();
    game.enable_touch_panel();
    assert!(game.in_title_screen());

    // Stage a valid map-less save (`map: null`) behind `Continue`!
    let valid_vn_save = serde_json::json!({
        "version": 3,
        "map": null,
        "player": { "x": 0, "y": 0, "facing": "down" },
        "flags": { "CHAPTER_2": true }
    })
    .to_string();
    assert!(game.boot_external_save(&valid_vn_save));
    assert!(game.in_title_screen());

    // Select `New Game` (Up -> A -> Down to Overwrite -> A):
    // Boa's throwing `main` MUST fail `preflight_dialogue_new_game`, keep the Title Screen
    // active (`export_save() == None`), and leave the staged `CHAPTER_2` save intact!
    press_btn(&mut game, GbButton::Up);
    press_btn(&mut game, GbButton::A);
    press_btn(&mut game, GbButton::Down);
    press_btn(&mut game, GbButton::A);

    assert!(
        game.in_title_screen(),
        "throwing Boa entry scene must fail New Game preflight and stay on Title Screen"
    );
    assert_eq!(game.export_save(), None);
    let slots = game.save_slots();
    assert!(
        slots[0].occupied && slots[0].file_exists,
        "staged Continue save must remain intact after failed Boa New Game preflight: {slots:?}"
    );
}

#[test]
fn ingame_save_menu_flags_incompatible_saves_and_requires_explicit_overwrite_confirmation() {
    let tmp = TestDir::new("menu-incompatible-save");
    let save_file = tmp.path().join(".dotzuki-save.json");
    let mut files = build_wild_test_files();
    files.insert(
        "data/maps/Town/script.scene".into(),
        br#"game_scene Town {
  @storyline("boot") {
    @trigger(map = "Town", on_enter = true)
    @say("") { "Ready" }
  }
}
"#
        .to_vec(),
    );

    // Seed Slot 2 (`slot = 1`) on disk with a save referencing a deleted map `"RemovedCave"`.
    let stale = dotzuki_runner::GameSave {
        version: 3,
        map: Some("RemovedCave".into()),
        player: dotzuki_runner::PlayerSave {
            x: 2,
            y: 3,
            facing: "down".into(),
            level: 0,
        },
        heal_point: None,
        flags: HashMap::from([("RECOVERABLE_PROGRESS".into(), true)]),
        lang: Some("en".into()),
        party: None,
        inventory: None,
        money: Some(777),
        party_roster: None,
        object_states: HashMap::new(),
        vars: HashMap::new(),
        mounted_ui: Vec::new(),
        completed_storylines: Default::default(),
        play_time_secs: 42,
        scripted_weather: None,
        scripted_ambient_tint: None,
        active_weather: None,
        active_ambient_tint: None,
        npc_states: Vec::new(),
    };
    stale.write_slot(&save_file, 1).unwrap();

    let mem: Arc<dyn dotzuki_runner::ProjectFiles> = Arc::new(MemoryFiles::new(files));
    let proj = LoadedProject::load_with_files(mem).unwrap();
    let mut game = RunnerGame::new(
        proj,
        RunnerOptions {
            headless: true,
            write_saves: true,
            save_file: Some(save_file.clone()),
            ..RunnerOptions::default()
        },
    )
    .unwrap();
    dismiss_all_text(&mut game);

    // Save current valid progress to Slot 1 (`slot = 0`).
    game.save_to_slot(0);
    let slots = game.save_slots();
    assert!(slots[0].occupied && slots[0].file_exists);
    assert!(!slots[1].occupied && slots[1].file_exists);
    assert!(!slots[2].occupied && !slots[2].file_exists);

    // Open Start menu -> `Save` (row 2).
    press_btn(&mut game, GbButton::Start);
    press_btn(&mut game, GbButton::Down);
    press_btn(&mut game, GbButton::Down);
    press_btn(&mut game, GbButton::A);

    let lines = game.menu_lines().expect("in-game save slot picker");
    assert!(lines[0].contains("Town"), "slot 1 occupied: {lines:?}");
    assert_eq!(
        lines[1], "2: (incompatible save)",
        "unresumable on-disk save must NOT appear as empty: {lines:?}"
    );
    assert_eq!(lines[2], "3: (empty)", "genuinely empty slot: {lines:?}");

    // Move Down to Slot 2 (`incompatible save`) and press A:
    // Must open `ConfirmOverwriteSave` defaulting to `Cancel` (row 0), NOT overwrite!
    press_btn(&mut game, GbButton::Down);
    press_btn(&mut game, GbButton::A);
    assert_eq!(
        game.menu_lines().expect("overwrite confirmation"),
        vec!["Cancel".to_string(), "Overwrite Slot 2".to_string()]
    );
    let preserved =
        dotzuki_runner::GameSave::load_slot(&save_file, 1).expect("slot 2 file still exists");
    assert_eq!(preserved.map.as_deref(), Some("RemovedCave"));
    assert_eq!(preserved.money, Some(777));

    // Pressing A on default `Cancel` returns to `SaveSlots` without touching Slot 2!
    press_btn(&mut game, GbButton::A);
    assert_eq!(
        game.menu_lines().expect("back to slot picker")[1],
        "2: (incompatible save)"
    );
    let preserved2 = dotzuki_runner::GameSave::load_slot(&save_file, 1)
        .expect("slot 2 still preserved after Cancel");
    assert_eq!(preserved2.map.as_deref(), Some("RemovedCave"));

    // Toggle to `Load` mode (`Right`) and press A on incompatible Slot 2 -> reports incompatible!
    press_btn(&mut game, GbButton::Right);
    press_btn(&mut game, GbButton::A);
    assert_eq!(
        game.menu_lines().expect("incompatible load note"),
        vec!["That save is incompatible.".to_string()]
    );
    press_btn(&mut game, GbButton::A); // dismiss note -> back to SaveSlots(Load)

    // Switch back to `Save` (`Left`), move to Slot 2, press A -> move Down to `Overwrite Slot 2` -> A!
    press_btn(&mut game, GbButton::Left);
    press_btn(&mut game, GbButton::Down);
    press_btn(&mut game, GbButton::A);
    press_btn(&mut game, GbButton::Down);
    press_btn(&mut game, GbButton::A);
    assert_eq!(
        game.menu_lines().expect("saved note"),
        vec!["Game saved.".to_string()]
    );
    let updated = dotzuki_runner::GameSave::load_slot(&save_file, 1)
        .expect("slot 2 overwritten after confirmation");
    assert_eq!(updated.map.as_deref(), Some("Town"));
    assert!(game.save_slots()[1].occupied);
}

#[test]
fn routed_main_on_enter_and_npc_talk_respect_after_and_priority_gates() {
    let mut files = build_wild_test_files();
    files.insert(
        "data/maps/Town/objects.json".into(),
        serde_json::to_vec(&serde_json::json!({
            "npcs": [
                {
                    "id": 1,
                    "name": "Elder",
                    "x": 3,
                    "y": 2,
                    "facing": "down",
                    "talk": "elder_late"
                },
                {
                    "id": 2,
                    "name": "Sage",
                    "x": 1,
                    "y": 2,
                    "facing": "down",
                    "talk": "sage_intro"
                }
            ],
            "warps": []
        }))
        .unwrap(),
    );
    files.insert(
        "data/maps/Town/script.scene".into(),
        br#"game_scene Town {
  @storyline("main") {
    @trigger(map = "Town", on_enter = true, after = "MAIN_READY")
    setFlag("MAIN_RAN")
    @say("Narrator") { "Unlocked main entry!" }
  }

  @storyline("elder_late") {
    @trigger(map = "Town", npc = "Elder", after = "QUEST_STARTED")
    setFlag("ELDER_LATE_RAN")
    @say("Elder") { "The shrine awaits." }
  }

  @storyline("sage_intro") {
    @trigger(map = "Town", npc = "Sage")
    setFlag("QUEST_STARTED")
    @say("Sage") { "Begin the trial." }
  }

  @storyline("sage_followup") {
    @trigger(map = "Town", npc = "Sage", after = "sage_intro")
    setFlag("MAIN_READY")
    @say("Sage") { "You are ready now." }
  }
}
"#
        .to_vec(),
    );

    let mem: Arc<dyn dotzuki_runner::ProjectFiles> = Arc::new(MemoryFiles::new(files));
    let proj = LoadedProject::load_with_files(mem).unwrap();
    let mut game = RunnerGame::new(
        proj,
        RunnerOptions {
            headless: true,
            ..RunnerOptions::default()
        },
    )
    .unwrap();

    // 1. On initial map entry, `main` has `@trigger(on_enter = true, after = "MAIN_READY")`,
    //    so it MUST NOT fire via the unconditional once-only `main` fallback!
    assert!(!game.flag("MAIN_RAN"), "gated main must not fire early");
    assert!(
        !game.flag("__played_main_Town"),
        "gated main must not burn __played_main_Town fallback flag"
    );
    assert_eq!(game.dialogue_text(), None);

    // 2. Talking to `Elder` (at (3, 2)) while `QUEST_STARTED` is false must NOT bypass
    //    `after = "QUEST_STARTED"` via Step 1 (`npc.talk = "elder_late"`), must NOT run
    //    `main`, and must NOT display the raw symbol `"elder_late"` as literal prose!
    game.debug_place(3, 3, Direction::Up);
    press_btn(&mut game, GbButton::A);
    assert!(!game.flag("ELDER_LATE_RAN"));
    assert!(!game.flag("MAIN_RAN"));
    assert_eq!(game.dialogue_text(), None);

    // 3. Talking to `Sage` (at (1, 2)):
    //    - 1st interaction runs `sage_intro` (sets `QUEST_STARTED`).
    //    - 2nd interaction advances to `sage_followup` (`after = "sage_intro"`, sets `MAIN_READY`)
    //      instead of being permanently shadowed by `npc.talk = "sage_intro"`!
    game.debug_place(1, 3, Direction::Up);
    press_btn(&mut game, GbButton::A);
    assert_eq!(game.dialogue_text(), Some("Sage: Begin the trial."));
    dismiss_all_text(&mut game);
    assert!(game.flag("QUEST_STARTED"));

    press_btn(&mut game, GbButton::A);
    assert_eq!(game.dialogue_text(), Some("Sage: You are ready now."));
    dismiss_all_text(&mut game);
    assert!(game.flag("MAIN_READY"));

    // 4. Now that `QUEST_STARTED` is true, talking to `Elder` unlocks `elder_late`!
    game.debug_place(3, 3, Direction::Up);
    press_btn(&mut game, GbButton::A);
    assert_eq!(game.dialogue_text(), Some("Elder: The shrine awaits."));
    assert!(game.flag("ELDER_LATE_RAN"));
}

#[cfg(feature = "script-boa")]
#[test]
fn diamond_scene_imports_execute_identically_in_native_and_boa() {
    for force_boa in [false, true] {
        let mut files = build_wild_test_files();
        files.insert(
            "data/maps/Town/common.scene".into(),
            br#"game_scene Common {
  @variables {
    realm = "Moonvale"
  }
  @storyline("bless_hero") {
    setFlag("COMMON_BLESSED")
  }
}
"#
            .to_vec(),
        );
        files.insert(
            "data/maps/Town/branch_a.scene".into(),
            br#"@import "common.scene"
game_scene BranchA {
  @variables {
    crestA = "Sun"
  }
  @storyline("invoke_a") {
    bless_hero()
    setFlag("RAN_A")
  }
}
"#
            .to_vec(),
        );
        files.insert(
            "data/maps/Town/branch_b.scene".into(),
            br#"@import "common.scene"
game_scene BranchB {
  @variables {
    crestB = "Star"
  }
  @storyline("invoke_b") {
    bless_hero()
    setFlag("RAN_B")
  }
}
"#
            .to_vec(),
        );
        let boa_block = if force_boa {
            "  @storyline(\"_force_boa\") {\n    @run {}\n  }\n"
        } else {
            ""
        };
        let script = format!(
            r#"@import "branch_a.scene"
@import "branch_b.scene"
game_scene Town {{
{boa_block}  @storyline("entry") {{
    @trigger(map = "Town", on_enter = true)
    invoke_a()
    invoke_b()
    @say("Guide") {{ "{{realm}}: {{crestA}} & {{crestB}}" }}
  }}
}}
"#
        );
        files.insert("data/maps/Town/script.scene".into(), script.into_bytes());

        let mem: Arc<dyn dotzuki_runner::ProjectFiles> = Arc::new(MemoryFiles::new(files));
        let proj = LoadedProject::load_with_files(mem).unwrap();
        let game = RunnerGame::new(
            proj,
            RunnerOptions {
                headless: true,
                ..RunnerOptions::default()
            },
        )
        .unwrap();

        assert!(
            game.flag("COMMON_BLESSED") && game.flag("RAN_A") && game.flag("RAN_B"),
            "diamond @import subroutines must execute cleanly (force_boa={force_boa})"
        );
        assert_eq!(
            game.dialogue_text(),
            Some("Guide: Moonvale: Sun & Star"),
            "diamond @import variables must evaluate without duplicate-let errors (force_boa={force_boa})"
        );
    }
}

#[test]
fn vertical_slice_recruiting_bryn_after_shrine_boss_preserves_completed_quest_state() {
    let vs_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/vertical-slice");
    let project = LoadedProject::load(&vs_root).expect("load examples/vertical-slice");
    let mut game = RunnerGame::new(
        project,
        RunnerOptions {
            headless: true,
            ..RunnerOptions::default()
        },
    )
    .unwrap();

    // Start New Game from Title Screen and finish intro dialogue.
    press_btn(&mut game, GbButton::A);
    for _ in 0..35 {
        if game.dialogue_text().is_some() {
            break;
        }
        step_frame(&mut game, 0);
    }
    dismiss_all_text(&mut game);
    assert_eq!(
        game.var("questStep"),
        Some(&dotzuki_runner::save::SaveVar::Number(1.0))
    );

    // Simulate clearing the Shrine Boss BEFORE recruiting Bryn (either via the Guide's
    // "Shrine Boss Trial" or at the Clearing Shrine pedestal).
    let mut snapshot =
        dotzuki_runner::GameSave::from_json(&game.export_save().expect("active save")).unwrap();
    snapshot.flags.insert("CLEARED_SHRINE_BOSS".into(), true);
    snapshot.vars.insert(
        "questStep".into(),
        dotzuki_runner::save::SaveVar::Number(3.0),
    );
    snapshot.vars.insert(
        "questTitle".into(),
        dotzuki_runner::save::SaveVar::Text("Moonvale Hero!".into()),
    );
    assert!(game.import_save(&snapshot.to_json()));

    // Now talk to the Guide at (11, 6) and select Option 0 ("Recruit Bryn").
    game.debug_place(11, 7, Direction::Up);
    press_btn(&mut game, GbButton::A);
    dismiss_all_text(&mut game);

    assert!(
        game.party_state().unwrap().iter().any(|m| m.id == "bryn"),
        "Bryn must still join the party when recruited after Shrine Boss"
    );
    assert_eq!(
        game.var("questStep"),
        Some(&dotzuki_runner::save::SaveVar::Number(3.0)),
        "recruiting Bryn after clearing Shrine Boss must NOT regress questStep to 2"
    );
    assert_eq!(
        game.var("questTitle"),
        Some(&dotzuki_runner::save::SaveVar::Text(
            "Moonvale Hero!".into()
        )),
        "recruiting Bryn after clearing Shrine Boss must NOT regress questTitle"
    );
}

#[test]
fn imported_storyline_bodies_preserve_declaring_scene_trigger_gates_for_npc_and_main() {
    let mut files = build_wild_test_files();
    files.insert(
        "data/maps/Town/objects.json".into(),
        serde_json::to_vec(&serde_json::json!({
            "npcs": [
                {
                    "id": 1,
                    "name": "Elder",
                    "x": 3,
                    "y": 2,
                    "facing": "down",
                    "talk": "shared_elder_secret"
                }
            ],
            "warps": []
        }))
        .unwrap(),
    );
    files.insert(
        "data/maps/Town/common.scene".into(),
        br#"game_scene Common {
  @storyline("main") {
    @trigger(map = "Town", on_enter = true, after = "MAIN_UNLOCKED")
    setFlag("IMPORTED_MAIN_RAN")
    @say("Narrator") { "Imported main opened!" }
  }

  @storyline("shared_elder_secret") {
    @trigger(map = "Town", npc = "Elder", after = "SECRET_UNLOCKED")
    setFlag("IMPORTED_SECRET_RAN")
    @say("Elder") { "Imported secret revealed!" }
  }
}
"#
        .to_vec(),
    );
    files.insert(
        "data/maps/Town/script.scene".into(),
        br#"/*
@import "commented_out_missing.scene"
*/
@import "common.scene"

game_scene Town {
  @storyline("helper") {
    setFlag("UNUSED")
  }
}
"#
        .to_vec(),
    );

    // Test both direct source loading AND `.dzpk` precompiled pack loading!
    let btree_files: std::collections::BTreeMap<String, Vec<u8>> =
        files.clone().into_iter().collect();
    let dzpk_bytes = dotzuki_runner::pack::encode_project_pack(&btree_files, serde_json::json!({}))
        .expect("encode dzpk");
    let pack_vfs: Arc<dyn dotzuki_runner::ProjectFiles> =
        Arc::new(dotzuki_runner::PackFiles::from_bytes(dzpk_bytes).expect("decode dzpk"));
    let src_vfs: Arc<dyn dotzuki_runner::ProjectFiles> = Arc::new(MemoryFiles::new(files));

    for (label, vfs) in [("source", src_vfs), ("dzpk", pack_vfs)] {
        let proj = LoadedProject::load_with_files(vfs).unwrap();
        let mut game = RunnerGame::new(
            proj,
            RunnerOptions {
                headless: true,
                ..RunnerOptions::default()
            },
        )
        .unwrap();

        // 1. `Town` imported `Common::main` (which has `after = "MAIN_UNLOCKED"`), so the
        //    implicit once-only `main` fallback must NOT fire on entry!
        assert!(
            !game.flag("IMPORTED_MAIN_RAN"),
            "imported after-gated main must not fire early ({label})"
        );
        assert!(!game.flag("__played_main_Town"));

        // 2. Talking to `Elder` (whose `talk` names imported `shared_elder_secret`) must NOT
        //    bypass `Common::shared_elder_secret`'s `after = "SECRET_UNLOCKED"` trigger gate!
        game.debug_place(3, 3, Direction::Up);
        press_btn(&mut game, GbButton::A);
        assert!(
            !game.flag("IMPORTED_SECRET_RAN"),
            "imported after-gated NPC storyline must not fire before prerequisite ({label})"
        );
        assert_eq!(game.dialogue_text(), None);

        // 3. Once `SECRET_UNLOCKED` is satisfied, talking to `Elder` activates the route!
        let mut snap = dotzuki_runner::GameSave::from_json(&game.export_save().unwrap()).unwrap();
        snap.flags.insert("SECRET_UNLOCKED".into(), true);
        assert!(game.import_save(&snap.to_json()));
        game.debug_place(3, 3, Direction::Up);
        press_btn(&mut game, GbButton::A);
        assert!(game.flag("IMPORTED_SECRET_RAN"), "({label})");
        assert_eq!(
            game.dialogue_text(),
            Some("Elder: Imported secret revealed!")
        );
    }
}

#[test]
fn mid_step_movement_is_transient_for_export_save_and_never_skips_coord_triggers() {
    let tmp = TestDir::new("mid-step-coord-trigger");
    let save_file = tmp.path().join(".dotzuki-save.json");
    let mut files = build_wild_test_files();
    files.insert(
        "data/maps/Town/script.scene".into(),
        br#"game_scene Town {
  @storyline("trap") {
    @trigger(map = "Town", coords = [4, 3])
    setFlag("STEPPED_ON_TRAP")
    @say("Trap") { "Click!" }
  }
}
"#
        .to_vec(),
    );

    let mem: Arc<dyn dotzuki_runner::ProjectFiles> = Arc::new(MemoryFiles::new(files));
    let proj = LoadedProject::load_with_files(Arc::clone(&mem)).unwrap();
    let mut game = RunnerGame::new(
        proj,
        RunnerOptions {
            headless: true,
            write_saves: true,
            save_file: Some(save_file.clone()),
            ..RunnerOptions::default()
        },
    )
    .unwrap();

    // Place stationary at (3, 3) facing Right (toward trap at (4, 3)).
    game.debug_place(3, 3, Direction::Right);
    assert!(
        game.export_save().is_some(),
        "stationary actor exports save"
    );

    // Advance 1 frame holding Right: step toward (4, 3) begins (`actor.is_moving() == true`),
    // interpolation has NOT finished yet, and trap has NOT fired yet.
    step_frame(&mut game, GbButton::Right.bit_mask());
    assert!(!game.flag("STEPPED_ON_TRAP"));
    let exported_mid_step = game.export_save().expect(
        "mid-step overworld save must export using settled origin tile for web/mobile autosaves",
    );
    let exported_parsed = dotzuki_runner::GameSave::from_json(&exported_mid_step).unwrap();
    assert_eq!(
        (exported_parsed.player.x, exported_parsed.player.y),
        (3, 3),
        "mid-step export_save must snap to settled origin tile (3, 3) so arrival triggers cannot be skipped"
    );

    // Restoring `export_save()` via `import_save()` and walking Right must still fire `trap`!
    let proj_web = LoadedProject::load_with_files(Arc::clone(&mem)).unwrap();
    let mut web_reloaded = RunnerGame::new(
        proj_web,
        RunnerOptions {
            headless: true,
            external_saves: true,
            ..RunnerOptions::default()
        },
    )
    .unwrap();
    assert!(web_reloaded.import_save(&exported_mid_step));
    assert_eq!(web_reloaded.player_tile(), (3, 3));
    for _ in 0..10 {
        step_frame(&mut web_reloaded, GbButton::Right.bit_mask());
    }
    assert!(
        web_reloaded.flag("STEPPED_ON_TRAP"),
        "completing the step after importing mid-step export_save must trigger coords = [4, 3]"
    );

    // Likewise, saving to a native slot mid-step records the settled origin tile (3, 3), NOT (4, 3)!
    game.save_to_slot(0);
    let disk_save = dotzuki_runner::GameSave::load_slot(&save_file, 0).unwrap();
    assert_eq!((disk_save.player.x, disk_save.player.y), (3, 3));

    // Reloading that slot and walking Right completes the step onto (4, 3) and fires `trap`!
    let proj2 = LoadedProject::load_with_files(mem).unwrap();
    let mut reloaded = RunnerGame::new(
        proj2,
        RunnerOptions {
            headless: true,
            save_file: Some(save_file),
            ..RunnerOptions::default()
        },
    )
    .unwrap();
    for _ in 0..10 {
        step_frame(&mut reloaded, GbButton::Right.bit_mask());
    }
    assert!(
        reloaded.flag("STEPPED_ON_TRAP"),
        "completing the step after reloading mid-step save must trigger coords = [4, 3]"
    );
}

#[cfg(feature = "modern-audio")]
#[test]
fn unscored_map_warp_stops_previous_bgm_and_scripted_weather_tint_survive_save_restore() {
    fn tiny_wav(freq_hz: f32) -> Vec<u8> {
        let rate = 8000u32;
        let samples = 4000u32;
        let data_len = samples * 2;
        let mut wav = Vec::with_capacity(44 + data_len as usize);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data_len).to_le_bytes());
        wav.extend_from_slice(b"WAVE");
        wav.extend_from_slice(b"fmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&rate.to_le_bytes());
        wav.extend_from_slice(&(rate * 2).to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_len.to_le_bytes());
        for i in 0..samples {
            let v = (i as f32 * 2.0 * std::f32::consts::PI * freq_hz / rate as f32).sin();
            wav.extend_from_slice(&((v * 20000.0) as i16).to_le_bytes());
        }
        wav
    }

    let tmp = TestDir::new("warp-bgm-and-scripted-weather-save");
    let save_file = tmp.path().join(".dotzuki-save.json");
    let mut files = build_wild_test_files();
    files.insert("data/audio/music/town.wav".into(), tiny_wav(440.0));
    files.insert(
        "data/maps/Town/map.tmx.json".into(),
        simple_tmx(6, 6, Some("music/town"), false),
    );
    files.insert(
        "data/maps/Town/objects.json".into(),
        serde_json::to_vec(&serde_json::json!({
            "npcs": [],
            "warps": [
                { "x": 4, "y": 3, "dest_map": "SilentCave", "dest_x": 2, "dest_y": 2 }
            ]
        }))
        .unwrap(),
    );
    files.insert(
        "data/maps/SilentCave/map.tmx.json".into(),
        simple_tmx(6, 6, None, false),
    );
    files.insert(
        "data/maps/SilentCave/tileset.png".into(),
        flat_tileset_png(),
    );
    files.insert(
        "data/maps/Town/script.scene".into(),
        br##"game_scene Town {
  @storyline("curse") {
    @trigger(map = "Town", coords = [2, 3])
    setWeather("snow")
    setAmbientTint("#20306080")
  }
}
"##
        .to_vec(),
    );

    let mem: Arc<dyn dotzuki_runner::ProjectFiles> = Arc::new(MemoryFiles::new(files));
    let proj = LoadedProject::load_with_files(Arc::clone(&mem)).unwrap();
    let mut game = RunnerGame::new(
        proj,
        RunnerOptions {
            headless: true,
            pcm_audio: true,
            write_saves: true,
            save_file: Some(save_file.clone()),
            ..RunnerOptions::default()
        },
    )
    .unwrap();

    // 1. Town boots with `music/town` playing.
    assert_eq!(game.audio().current_music_id(), Some("music/town"));

    // 2. Step onto (2, 3) to trigger scripted `snow` weather and `#20306080` ambient tint.
    game.debug_place(1, 3, Direction::Right);
    step_frame(&mut game, GbButton::Right.bit_mask());
    while game.is_player_moving() {
        step_frame(&mut game, 0);
    }
    assert_eq!(game.overworld_weather(), Some("snow"));
    let expected_tint = Some(Rgba::new(0x20, 0x30, 0x60, 0x80));
    assert_eq!(game.ambient_tint(), expected_tint);

    // 3. Export save + write native slot 0, then verify BOTH `import_save` (`resume_from`)
    //    AND `load_from_slot(0)` restore the scripted weather and ambient tint!
    let exported = game.export_save().expect("stable overworld save");
    game.save_to_slot(0);

    let mut fresh1 = RunnerGame::new(
        LoadedProject::load_with_files(Arc::clone(&mem)).unwrap(),
        RunnerOptions {
            headless: true,
            pcm_audio: true,
            fresh: true,
            ..RunnerOptions::default()
        },
    )
    .unwrap();
    assert_eq!(fresh1.overworld_weather(), None);
    assert_eq!(fresh1.ambient_tint(), None);
    assert!(fresh1.import_save(&exported));
    assert_eq!(
        fresh1.overworld_weather(),
        Some("snow"),
        "import_save must preserve scripted weather override"
    );
    assert_eq!(
        fresh1.ambient_tint(),
        expected_tint,
        "import_save must preserve scripted ambient tint override"
    );

    let mut fresh2 = RunnerGame::new(
        LoadedProject::load_with_files(mem).unwrap(),
        RunnerOptions {
            headless: true,
            pcm_audio: true,
            fresh: true,
            save_file: Some(save_file),
            ..RunnerOptions::default()
        },
    )
    .unwrap();
    assert!(fresh2.load_from_slot(0));
    assert_eq!(
        fresh2.overworld_weather(),
        Some("snow"),
        "load_from_slot must preserve scripted weather override"
    );
    assert_eq!(
        fresh2.ambient_tint(),
        expected_tint,
        "load_from_slot must preserve scripted ambient tint override"
    );

    // 4. Walk onto warp (4, 3) -> unscored `SilentCave`:
    //    `music/town` MUST stop, while the restored scripted `snow` weather & ambient tint carry over!
    fresh1.debug_place(3, 3, Direction::Right);
    for _ in 0..45 {
        step_frame(&mut fresh1, GbButton::Right.bit_mask());
    }
    assert_eq!(fresh1.current_map_id(), Some("SilentCave"));
    assert_eq!(
        fresh1.audio().current_music_id(),
        None,
        "warping from scored Town to unscored SilentCave must stop previous map music"
    );
    assert_eq!(fresh1.overworld_weather(), Some("snow"));
    assert_eq!(fresh1.ambient_tint(), expected_tint);
}

#[test]
fn manual_talk_consumes_npc_sight_flag_without_retriggering_los_approach() {
    let mut files = build_wild_test_files();
    files.insert(
        "data/maps/Town/objects.json".into(),
        serde_json::to_vec(&serde_json::json!({
            "npcs": [
                {
                    "id": 1,
                    "name": "Scout",
                    "x": 3,
                    "y": 3,
                    "facing": "down",
                    "sightRange": 4,
                    "talk": "scout_talk"
                }
            ],
            "warps": []
        }))
        .unwrap(),
    );
    files.insert(
        "data/maps/Town/script.scene".into(),
        br#"game_scene Town {
  @storyline("scout_talk") {
    @trigger(map = "Town", npc = "Scout")
    addVar("talkCount", 1)
    @speaker("Scout") {
      "Stay alert!"
    }
  }
}
"#
        .to_vec(),
    );

    let proj = LoadedProject::load_with_files(Arc::new(MemoryFiles::new(files))).unwrap();
    let mut game = RunnerGame::new(
        proj,
        RunnerOptions {
            headless: true,
            ..RunnerOptions::default()
        },
    )
    .unwrap();

    // Place player BEHIND Scout at (3, 2) facing Down (Scout at (3, 3) faces Down).
    game.debug_place(3, 2, Direction::Down);
    step_frame(&mut game, 0);
    assert_eq!(game.dialogue_text(), None);

    // Manually press A from behind: Scout turns Up toward player and runs `scout_talk` ONCE.
    press_btn(&mut game, GbButton::A);
    assert_eq!(game.dialogue_text(), Some("Scout: Stay alert!"));
    dismiss_all_text(&mut game);
    assert_eq!(
        game.var("talkCount"),
        Some(&dotzuki_runner::save::SaveVar::Number(1.0))
    );

    // Advance 60 idle overworld frames: Scout is now facing Up toward the adjacent player,
    // and MUST NOT trigger a duplicate sight approach / conversation!
    for _ in 0..60 {
        step_frame(&mut game, 0);
    }
    assert_eq!(game.dialogue_text(), None);
    assert_eq!(
        game.var("talkCount"),
        Some(&dotzuki_runner::save::SaveVar::Number(1.0)),
        "manual talk with sight-enabled NPC must not retrigger sight encounter"
    );
}

#[cfg(feature = "script-boa")]
#[test]
fn set_lang_updates_suspended_native_and_boa_scene_vms_mid_storyline() {
    for force_boa in [false, true] {
        let mut files = build_wild_test_files();
        let boa_block = if force_boa {
            "  @storyline(\"_force_boa\") {\n    @run {}\n  }\n"
        } else {
            ""
        };
        let script = format!(
            r#"game_scene Town {{
{boa_block}  @storyline("bilingual") {{
    @trigger(map = "Town", on_enter = true)
    @say("Guide") {{
      @t("First line", "第一句")
    }}
    @say("Guide") {{
      @t("Second line", "第二句")
    }}
    @choice {{
      @option(@t("Yes", "是")) {{
        @say("Guide") {{ @t("Picked yes", "选择了是") }}
      }}
      @option(@t("No", "否")) {{
        @say("Guide") {{ @t("Picked no", "选择了否") }}
      }}
    }}
  }}
}}
"#
        );
        files.insert("data/maps/Town/script.scene".into(), script.into_bytes());

        let proj = LoadedProject::load_with_files(Arc::new(MemoryFiles::new(files))).unwrap();
        let mut game = RunnerGame::new(
            proj,
            RunnerOptions {
                lang: "en".into(),
                headless: true,
                ..RunnerOptions::default()
            },
        )
        .unwrap();

        assert_eq!(
            game.dialogue_text(),
            Some("Guide: First line"),
            "initial English line (force_boa={force_boa})"
        );
        // Switch language to Chinese WHILE the scene VM is suspended on line 1!
        game.set_lang("zh");
        press_btn(&mut game, GbButton::A);
        assert_eq!(
            game.dialogue_text(),
            Some("Guide: 第二句"),
            "suspended VM must switch subsequent @t lines to zh (force_boa={force_boa})"
        );

        press_btn(&mut game, GbButton::A);
        assert_eq!(
            game.choice_options(),
            Some(["是".to_string(), "否".to_string()].as_slice()),
            "suspended VM must switch subsequent @choice options to zh (force_boa={force_boa})"
        );

        // Switch back to English before confirming option 0!
        game.set_lang("en");
        press_btn(&mut game, GbButton::A);
        assert_eq!(
            game.dialogue_text(),
            Some("Guide: Picked yes"),
            "suspended VM must switch back to en mid-choice (force_boa={force_boa})"
        );
    }
}

#[test]
fn scripted_weather_and_tint_override_saved_map_defaults_across_restore_while_keeping_warp_precedence(
) {
    let tmp = TestDir::new("override-map-default-weather-save");
    let save_file = tmp.path().join(".dotzuki-save.json");
    let mut files = build_wild_test_files();
    files.insert(
        "data/maps/Town/objects.json".into(),
        serde_json::to_vec(&serde_json::json!({
            "weather": "rain",
            "ambientTint": "#10203040",
            "npcs": [],
            "warps": [
                { "x": 4, "y": 3, "dest_map": "Desert", "dest_x": 2, "dest_y": 2 }
            ]
        }))
        .unwrap(),
    );
    files.insert(
        "data/maps/Desert/map.tmx.json".into(),
        simple_tmx(6, 6, None, false),
    );
    files.insert("data/maps/Desert/tileset.png".into(), flat_tileset_png());
    files.insert(
        "data/maps/Desert/objects.json".into(),
        serde_json::to_vec(&serde_json::json!({
            "weather": "sandstorm",
            "ambientTint": "#60401050",
            "npcs": [],
            "warps": []
        }))
        .unwrap(),
    );
    files.insert(
        "data/maps/Town/script.scene".into(),
        br##"game_scene Town {
  @storyline("freeze") {
    @trigger(map = "Town", coords = [2, 3])
    setWeather("snow")
    setAmbientTint("#20408090")
  }
}
"##
        .to_vec(),
    );

    let mem: Arc<dyn dotzuki_runner::ProjectFiles> = Arc::new(MemoryFiles::new(files));
    let mut game = RunnerGame::new(
        LoadedProject::load_with_files(Arc::clone(&mem)).unwrap(),
        RunnerOptions {
            headless: true,
            write_saves: true,
            save_file: Some(save_file.clone()),
            ..RunnerOptions::default()
        },
    )
    .unwrap();

    // Initially displays Town's declared `"rain"` and `#10203040` tint.
    assert_eq!(game.overworld_weather(), Some("rain"));
    assert_eq!(game.ambient_tint(), Some(Rgba::new(0x10, 0x20, 0x30, 0x40)));

    // Step onto (2, 3) to override Town's rain/tint with `"snow"` and `#20408090`.
    game.debug_place(1, 3, Direction::Right);
    step_frame(&mut game, GbButton::Right.bit_mask());
    while game.is_player_moving() {
        step_frame(&mut game, 0);
    }
    let snow_tint = Some(Rgba::new(0x20, 0x40, 0x80, 0x90));
    assert_eq!(game.overworld_weather(), Some("snow"));
    assert_eq!(game.ambient_tint(), snow_tint);

    let exported = game.export_save().expect("stable overworld save");
    game.save_to_slot(0);

    // Restoring via `import_save` AND `load_from_slot(0)` on Town MUST keep `"snow"` + `snow_tint`!
    let mut resumed_web = RunnerGame::new(
        LoadedProject::load_with_files(Arc::clone(&mem)).unwrap(),
        RunnerOptions {
            headless: true,
            fresh: true,
            ..RunnerOptions::default()
        },
    )
    .unwrap();
    assert!(resumed_web.import_save(&exported));
    assert_eq!(resumed_web.overworld_weather(), Some("snow"));
    assert_eq!(resumed_web.ambient_tint(), snow_tint);

    let mut resumed_disk = RunnerGame::new(
        LoadedProject::load_with_files(mem).unwrap(),
        RunnerOptions {
            headless: true,
            fresh: true,
            save_file: Some(save_file),
            ..RunnerOptions::default()
        },
    )
    .unwrap();
    assert!(resumed_disk.load_from_slot(0));
    assert_eq!(resumed_disk.overworld_weather(), Some("snow"));
    assert_eq!(resumed_disk.ambient_tint(), snow_tint);

    // Subsequently warping from Town to Desert MUST still give Desert's declared `"sandstorm"` precedence!
    resumed_web.debug_place(3, 3, Direction::Right);
    for _ in 0..45 {
        step_frame(&mut resumed_web, GbButton::Right.bit_mask());
    }
    assert_eq!(resumed_web.current_map_id(), Some("Desert"));
    assert_eq!(resumed_web.overworld_weather(), Some("sandstorm"));
    assert_eq!(
        resumed_web.ambient_tint(),
        Some(Rgba::new(0x60, 0x40, 0x10, 0x50))
    );
}

#[cfg(feature = "script-boa")]
#[test]
fn routed_storyline_named_scene_onload_respects_after_gate_in_native_and_boa() {
    for force_boa in [false, true] {
        let mut files = build_wild_test_files();
        let boa_block = if force_boa {
            "  @storyline(\"_force_boa\") {\n    @run {}\n  }\n"
        } else {
            ""
        };
        let script = format!(
            r#"game_scene Town {{
{boa_block}  @storyline("TownOnLoad") {{
    @trigger(map = "Town", on_enter = true, after = "UNLOCK_TOWN_ONLOAD")
    setFlag("GATED_ONLOAD_STORY_RAN")
    @say("Narrator") {{ "Should be gated!" }}
  }}
}}
"#
        );
        files.insert("data/maps/Town/script.scene".into(), script.into_bytes());

        let proj = LoadedProject::load_with_files(Arc::new(MemoryFiles::new(files))).unwrap();
        let game = RunnerGame::new(
            proj,
            RunnerOptions {
                headless: true,
                ..RunnerOptions::default()
            },
        )
        .unwrap();

        assert!(
            !game.flag("GATED_ONLOAD_STORY_RAN"),
            "storyline named TownOnLoad with unmet after gate must not fire via @on_load fallback (force_boa={force_boa})"
        );
        assert_eq!(game.dialogue_text(), None);
    }
}

#[cfg(feature = "script-boa")]
#[test]
fn exported_storyline_prefix_in_npc_talk_respects_after_gates_and_explicit_dual_names() {
    for force_boa in [false, true] {
        let mut files = build_wild_test_files();
        files.insert(
            "data/maps/Town/objects.json".into(),
            serde_json::to_vec(&serde_json::json!({
                "npcs": [
                    {
                        "id": 1,
                        "name": "Guide",
                        "x": 3,
                        "y": 2,
                        "facing": "down",
                        "talk": "storyline_help"
                    },
                    {
                        "id": 2,
                        "name": "Twin",
                        "x": 1,
                        "y": 2,
                        "facing": "down",
                        "talk": "storyline_dual"
                    }
                ],
                "warps": []
            }))
            .unwrap(),
        );
        let boa_block = if force_boa {
            "  @storyline(\"_force_boa\") {\n    @run {}\n  }\n"
        } else {
            ""
        };
        // 1. `@storyline("help")` has an unmet `after = "HELP_UNLOCKED"` prerequisite, while
        //    Guide's `talk` uses the generated export name `"storyline_help"`!
        // 2. `@storyline("dual")` IS gated by `after = "NEVER_SET"`, while `@storyline("storyline_dual")`
        //    is ALSO explicitly declared WITHOUT a trigger — Twin's `talk: "storyline_dual"` must
        //    run the explicitly declared `@storyline("storyline_dual")`, NOT `@storyline("dual")`!
        let script = format!(
            r#"game_scene Town {{
{boa_block}  @storyline("help") {{
    @trigger(map = "Town", npc = "Guide", after = "HELP_UNLOCKED")
    setFlag("HELP_RAN")
    @say("Guide") {{ "Secret help!" }}
  }}

  @storyline("dual") {{
    @trigger(map = "Town", npc = "Twin", after = "NEVER_SET")
    setFlag("LOCKED_DUAL_RAN")
    @say("Twin") {{ "Locked dual!" }}
  }}

  @storyline("storyline_dual") {{
    setFlag("EXPLICIT_STORYLINE_DUAL_RAN")
    @say("Twin") {{ "Explicit storyline_dual!" }}
  }}
}}
"#
        );
        files.insert("data/maps/Town/script.scene".into(), script.into_bytes());

        let proj = LoadedProject::load_with_files(Arc::new(MemoryFiles::new(files))).unwrap();
        let mut game = RunnerGame::new(
            proj,
            RunnerOptions {
                headless: true,
                ..RunnerOptions::default()
            },
        )
        .unwrap();

        // Talking to Guide (`talk: "storyline_help"`) MUST NOT bypass `@storyline("help")`'s `after` gate!
        game.debug_place(3, 3, Direction::Up);
        press_btn(&mut game, GbButton::A);
        assert!(
            !game.flag("HELP_RAN"),
            "npc.talk = 'storyline_help' must not bypass unmet after gate on @storyline('help') (force_boa={force_boa})"
        );
        assert_eq!(game.dialogue_text(), None);

        // Talking to Twin (`talk: "storyline_dual"`) MUST resolve the explicitly declared
        // `@storyline("storyline_dual")` instead of colliding with locked `@storyline("dual")`!
        game.debug_place(1, 3, Direction::Up);
        press_btn(&mut game, GbButton::A);
        assert!(
            game.flag("EXPLICIT_STORYLINE_DUAL_RAN") && !game.flag("LOCKED_DUAL_RAN"),
            "explicit @storyline('storyline_dual') must remain distinct from @storyline('dual') (force_boa={force_boa})"
        );
        assert_eq!(game.dialogue_text(), Some("Twin: Explicit storyline_dual!"));
    }
}

#[test]
fn locked_sight_encounter_does_not_consume_sight_flag_until_after_prerequisite_unlocks() {
    let mut files = build_wild_test_files();
    files.insert(
        "data/maps/Town/objects.json".into(),
        serde_json::to_vec(&serde_json::json!({
            "npcs": [
                {
                    "id": 1,
                    "name": "Scout",
                    "x": 1,
                    "y": 3,
                    "facing": "right",
                    "sightRange": 3,
                    "sightFlag": "SCOUT_SPOTTED"
                }
            ],
            "warps": []
        }))
        .unwrap(),
    );
    files.insert(
        "data/maps/Town/script.scene".into(),
        br#"game_scene Town {
  @storyline("scout_ambush") {
    @trigger(map = "Town", npc = "Scout", after = "BADGE_EARNED")
    setFlag("AMBUSH_RAN")
    @say("Scout") { "Halt, badge holder!" }
  }
}
"#
        .to_vec(),
    );

    let proj = LoadedProject::load_with_files(Arc::new(MemoryFiles::new(files))).unwrap();
    let mut game = RunnerGame::new(
        proj,
        RunnerOptions {
            headless: true,
            ..RunnerOptions::default()
        },
    )
    .unwrap();

    // Place player directly in Scout's line of sight (tile (3, 3), 2 tiles right of (1, 3))
    // BEFORE `BADGE_EARNED` is set: Scout must NOT pop "!", walk over, or set `SCOUT_SPOTTED`!
    game.debug_place(3, 3, Direction::Left);
    for _ in 0..45 {
        step_frame(&mut game, 0);
    }
    assert!(
        !game.flag("SCOUT_SPOTTED"),
        "sight encounter whose only route is locked must not consume sightFlag"
    );
    assert!(!game.flag("AMBUSH_RAN"));
    assert_eq!(game.dialogue_text(), None);

    // Unlock `BADGE_EARNED` via save round-trip: on the very next overworld frames,
    // Scout MUST now automatically spot, approach, and run `scout_ambush`!
    let mut save = dotzuki_runner::GameSave::from_json(&game.export_save().unwrap()).unwrap();
    save.flags.insert("BADGE_EARNED".to_string(), true);
    assert!(game.import_save(&save.to_json()));

    for _ in 0..60 {
        step_frame(&mut game, 0);
        if game.dialogue_text().is_some() {
            break;
        }
    }
    assert!(
        game.flag("SCOUT_SPOTTED") && game.flag("AMBUSH_RAN"),
        "unlocked sight encounter must automatically engage once prerequisite is satisfied"
    );
    assert_eq!(game.dialogue_text(), Some("Scout: Halt, badge holder!"));
}

#[test]
fn failed_overwrite_save_reports_error_and_preserves_previous_active_save_slot() {
    let tmp = std::env::temp_dir().join(format!(
        "dotzuki_failed_overwrite_save_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&tmp).unwrap();
    let save_base = tmp.join("game.sav.json");
    let slot0_path = dotzuki_runner::save::slot_path(&save_base, 0);
    let slot1_path = dotzuki_runner::save::slot_path(&save_base, 1);
    let slot1_tmp_blocker = slot1_path.with_extension("json.tmp");

    let mut files = build_wild_test_files();
    files.insert(
        "data/maps/Town/script.scene".into(),
        b"game_scene Town {\n}\n".to_vec(),
    );
    let proj = LoadedProject::load_with_files(Arc::new(MemoryFiles::new(files))).unwrap();
    let mut game = RunnerGame::new(
        proj,
        RunnerOptions {
            headless: true,
            write_saves: true,
            save_file: Some(save_base.clone()),
            ..RunnerOptions::default()
        },
    )
    .unwrap();

    // 1. Save cleanly into slot 0 first so `active_save_slot == 0`.
    game.debug_place(2, 2, Direction::Down);
    assert!(game.save_to_slot(0));
    assert!(slot0_path.is_file());

    // 2. Plant an incompatible save file at slot 1 AND block atomic temp-file writes to slot 1
    //    by placing a non-empty directory at `slot1_tmp_blocker` (`*.json.tmp`), simulating an
    //    unwritable target slot without needing root/chmod tricks!
    std::fs::write(&slot1_path, b"{corrupt incompatible save").unwrap();
    std::fs::create_dir_all(slot1_tmp_blocker.join("nested")).unwrap();

    // Direct API check: `save_to_slot(1)` returns `false` and leaves slot 1 intact.
    assert!(!game.save_to_slot(1));
    assert_eq!(
        std::fs::read(&slot1_path).unwrap(),
        b"{corrupt incompatible save"
    );

    // 3. Drive the Start-menu `SaveSlots` -> slot 1 -> `ConfirmOverwriteSave` -> `Overwrite` flow:
    //    Root menu: 0=Party, 1=Bag, 2=Save
    press_btn(&mut game, GbButton::Start);
    press_btn(&mut game, GbButton::Down);
    press_btn(&mut game, GbButton::Down);
    press_btn(&mut game, GbButton::A); // open SaveSlots (cursor starts at active_save_slot = 0)
    press_btn(&mut game, GbButton::Down); // move to slot 1 (incompatible)
    press_btn(&mut game, GbButton::A); // opens ConfirmOverwriteSave (cursor 0 = Cancel)
    press_btn(&mut game, GbButton::Down); // move to Overwrite (cursor 1)
    press_btn(&mut game, GbButton::A); // confirm Overwrite -> write fails!

    // Render frame to confirm `"Save failed."` (not `"Game saved."`) is shown, and verify
    // subsequent stable-state autosaves (`write_save_now` / `save_to_slot(0)`) still target slot 0!
    assert_eq!(
        std::fs::read(&slot1_path).unwrap(),
        b"{corrupt incompatible save"
    );
    // Dismiss the `"Save failed."` note: returns to `SaveSlots` with cursor on `active_save_slot` (0!),
    // so pressing `A` immediately saves into slot 0 cleanly!
    game.debug_place(3, 2, Direction::Right);
    press_btn(&mut game, GbButton::A); // dismiss "Save failed." -> back to SaveSlots at cursor = active_save_slot (0)
    press_btn(&mut game, GbButton::A); // save at current cursor -> must save to slot 0 (NOT slot 1!)
    let reloaded_slot0 = dotzuki_runner::GameSave::load(&slot0_path).expect("slot 0 updated");
    assert_eq!(
        (reloaded_slot0.player.x, reloaded_slot0.player.y),
        (3, 2),
        "active_save_slot must remain 0 after failed overwrite on slot 1"
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

#[cfg(feature = "script-boa")]
#[test]
fn subroutine_completions_unlock_after_gates_in_native_and_boa_while_excluding_failed_calls() {
    for force_boa in [false, true] {
        let mut files = build_wild_test_files();
        files.insert(
            "data/maps/Town/objects.json".into(),
            serde_json::to_vec(&serde_json::json!({
                "npcs": [
                    { "id": 1, "name": "Guide", "x": 2, "y": 2, "facing": "down" },
                    { "id": 2, "name": "Clerk", "x": 3, "y": 2, "facing": "down" },
                    { "id": 3, "name": "Caller", "x": 1, "y": 2, "facing": "down", "talk": "runFailingSub" },
                    { "id": 4, "name": "Guard", "x": 4, "y": 2, "facing": "down" }
                ],
                "warps": []
            }))
            .unwrap(),
        );
        let fail_body = if force_boa {
            "    @run {\n      throw new Error(\"boom\");\n    }\n"
        } else {
            "    bad = 42\n    @each item in bad {\n      setFlag(\"UNREACHABLE\")\n    }\n"
        };
        let script = format!(
            r#"game_scene Town {{
  @storyline("grantStarterPack") {{
    setFlag("STARTER_GIVEN")
  }}

  @storyline("earlyExitHelper") {{
    setFlag("EARLY_HELPER_ENTERED")
    @if (true) {{
      return
    }}
    setFlag("UNREACHABLE_AFTER_RETURN")
  }}

  @storyline("failingHelper") {{
{fail_body}  }}

  @storyline("runFailingSub") {{
    failingHelper()
    setFlag("AFTER_FAIL_CALL")
  }}

  @storyline("boot") {{
    @trigger(map = "Town", on_enter = true)
    grantStarterPack()
    unused = earlyExitHelper()
    @say("Narrator") {{ "Boot helpers complete." }}
  }}

  @storyline("afterGrant") {{
    @trigger(map = "Town", npc = "Guide", after = "grantStarterPack")
    @say("Guide") {{ "Starter pack verified!" }}
  }}

  @storyline("afterEarly") {{
    @trigger(map = "Town", npc = "Clerk", after = "earlyExitHelper")
    @say("Clerk") {{ "Early return verified!" }}
  }}

  @storyline("afterFailing") {{
    @trigger(map = "Town", npc = "Guard", after = "failingHelper")
    @say("Guard") {{ "Should stay locked!" }}
  }}
}}
"#
        );
        files.insert("data/maps/Town/script.scene".into(), script.into_bytes());

        let proj = LoadedProject::load_with_files(Arc::new(MemoryFiles::new(files))).unwrap();
        let mut game = RunnerGame::new(
            proj,
            RunnerOptions {
                headless: true,
                ..RunnerOptions::default()
            },
        )
        .unwrap();

        // Even while `main` is still suspended on `"Narrator: Boot helpers complete."`,
        // `snapshot_save()` already includes both completed subroutines!
        assert_eq!(
            game.dialogue_text(),
            Some("Narrator: Boot helpers complete.")
        );
        let live_snap = game.snapshot_save();
        assert!(
            live_snap.completed_storylines.contains("grantStarterPack")
                && live_snap.completed_storylines.contains("earlyExitHelper"),
            "live snapshot must include completed subroutines (force_boa={force_boa}): {:?}",
            live_snap.completed_storylines
        );

        // Dismiss boot dialogue so `finish_scene` commits subroutine completions.
        press_btn(&mut game, GbButton::A);
        assert_eq!(game.dialogue_text(), None);
        assert!(!game.flag("UNREACHABLE_AFTER_RETURN"));

        // 1. Guide's `after = "grantStarterPack"` route is now unlocked!
        game.debug_place(2, 3, Direction::Up);
        press_btn(&mut game, GbButton::A);
        assert_eq!(game.dialogue_text(), Some("Guide: Starter pack verified!"));
        press_btn(&mut game, GbButton::A);

        // 2. Clerk's `after = "earlyExitHelper"` route (early `return`) is ALSO unlocked!
        game.debug_place(3, 3, Direction::Up);
        press_btn(&mut game, GbButton::A);
        assert_eq!(game.dialogue_text(), Some("Clerk: Early return verified!"));
        press_btn(&mut game, GbButton::A);

        // 3. Talking to Caller invokes `failingHelper()`, which errors mid-subroutine:
        //    NEITHER `failingHelper` NOR `runFailingSub` may be recorded as completed!
        game.debug_place(1, 3, Direction::Up);
        press_btn(&mut game, GbButton::A);
        assert!(!game.flag("AFTER_FAIL_CALL"));

        game.debug_place(4, 3, Direction::Up);
        press_btn(&mut game, GbButton::A);
        assert_eq!(
            game.dialogue_text(),
            None,
            "failed subroutine must not unlock after = 'failingHelper' route (force_boa={force_boa})"
        );
    }
}

#[cfg(feature = "script-boa")]
#[test]
fn failed_sight_encounter_suppresses_auto_retrigger_until_player_leaves_sight_while_allowing_manual_retry(
) {
    for (force_boa, manual_retry) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut files = build_wild_test_files();
        files.insert(
            "data/maps/Town/objects.json".into(),
            serde_json::to_vec(&serde_json::json!({
                "npcs": [
                    {
                        "id": 1,
                        "name": "Scout",
                        "x": 1,
                        "y": 3,
                        "facing": "right",
                        "sightRange": 3,
                        "sightFlag": "SCOUT_LOS"
                    }
                ],
                "warps": []
            }))
            .unwrap(),
        );
        let fail_body = if force_boa {
            "    @run {\n      throw new Error(\"startup failure\");\n    }\n"
        } else {
            "    bad = 42\n    @each item in bad {\n      setFlag(\"NEVER\")\n    }\n"
        };
        let script = format!(
            r#"game_scene Town {{
  @storyline("scout_sight") {{
    @trigger(map = "Town", npc = "Scout")
    @if (!getFlag("FIX_UNLOCKED")) {{
{fail_body}    }}
    setFlag("FIXED_SIGHT_RAN")
    @say("Scout") {{ "Recovered encounter!" }}
  }}

  @storyline("arm_fix") {{
    @trigger(map = "Town", coord = [4, 3])
    setFlag("FIX_UNLOCKED")
  }}
}}
"#
        );
        files.insert("data/maps/Town/script.scene".into(), script.into_bytes());

        let proj = LoadedProject::load_with_files(Arc::new(MemoryFiles::new(files))).unwrap();
        let mut game = RunnerGame::new(
            proj,
            RunnerOptions {
                headless: true,
                ..RunnerOptions::default()
            },
        )
        .unwrap();

        // Place player at (3, 3) in Scout's sight (2 tiles right of (1, 3)):
        // Scout approaches 1 tile to (2, 3), `broken_sight` fails startup, and `SCOUT_LOS` rolls back!
        game.debug_place(3, 3, Direction::Left);
        for _ in 0..60 {
            step_frame(&mut game, 0);
        }
        assert!(
            !game.flag("SCOUT_LOS"),
            "failed sight storyline must roll back SCOUT_LOS (force_boa={force_boa})"
        );

        // Player MUST NOT be trapped: step Right to (4, 3) (still inside Scout's 3-tile sight ray
        // from (2, 3)!), firing `arm_fix` (`FIX_UNLOCKED = true`) while remaining suppressed!
        step_frame(&mut game, GbButton::Right.bit_mask());
        while game.is_player_moving() {
            step_frame(&mut game, 0);
        }
        assert_eq!(game.snapshot_save().player.x, 4);
        assert!(game.flag("FIX_UNLOCKED"));
        for _ in 0..20 {
            step_frame(&mut game, 0);
        }
        assert!(
            !game.flag("FIXED_SIGHT_RAN"),
            "automatic sight retry must stay suppressed until player leaves sight"
        );

        if manual_retry {
            // Walk Left back adjacent to Scout at (3, 3) (still inside sight) and press A manually:
            // manual retry MUST succeed even while automatic sight attempts are suppressed!
            step_frame(&mut game, GbButton::Left.bit_mask());
            while game.is_player_moving() {
                step_frame(&mut game, 0);
            }
            press_btn(&mut game, GbButton::A);
            assert!(
                game.flag("SCOUT_LOS") && game.flag("FIXED_SIGHT_RAN"),
                "manual A-button retry must succeed while still in sight (force_boa={force_boa})"
            );
            assert_eq!(game.dialogue_text(), Some("Scout: Recovered encounter!"));
        } else {
            // Step Down out of Scout's sight ray to (4, 4), lifting suppression, then step Up
            // back into sight at (4, 3): automatic encounter MUST now re-engage!
            step_frame(&mut game, GbButton::Down.bit_mask());
            while game.is_player_moving() {
                step_frame(&mut game, 0);
            }
            step_frame(&mut game, GbButton::Up.bit_mask());
            while game.is_player_moving() {
                step_frame(&mut game, 0);
            }
            for _ in 0..45 {
                step_frame(&mut game, 0);
                if game.dialogue_text().is_some() {
                    break;
                }
            }
            assert!(
                game.flag("SCOUT_LOS") && game.flag("FIXED_SIGHT_RAN"),
                "re-entering sight after leaving must retry automatic encounter (force_boa={force_boa})"
            );
            assert_eq!(game.dialogue_text(), Some("Scout: Recovered encounter!"));
        }
    }
}

#[test]
fn out_of_range_save_slots_are_rejected_and_mid_warp_restore_clears_transition() {
    let tmp = TestDir::new("save-slot-bounds-and-warp-cancel");
    let save_file = tmp.path().join(".dotzuki-save.json");
    let mut files = build_wild_test_files();
    files.insert(
        "data/maps/Town/objects.json".into(),
        serde_json::to_vec(&serde_json::json!({
            "npcs": [],
            "warps": [
                { "x": 3, "y": 2, "dest_map": "Forest", "dest_x": 1, "dest_y": 1 }
            ]
        }))
        .unwrap(),
    );
    files.insert(
        "data/maps/Town/script.scene".into(),
        b"game_scene Town {\n  @storyline(\"mark_slot0\") {\n    @trigger(map = \"Town\", coord = [2, 2])\n    setFlag(\"SLOT0_GUARD\")\n  }\n  @storyline(\"mark_slot1\") {\n    @trigger(map = \"Town\", coord = [4, 4])\n    setFlag(\"SLOT1_ACTIVE\")\n  }\n}\n"
            .to_vec(),
    );
    files.insert(
        "data/maps/Forest/map.tmx.json".into(),
        simple_tmx(6, 6, None, false),
    );
    files.insert("data/maps/Forest/tileset.png".into(), flat_tileset_png());

    let proj = LoadedProject::load_with_files(Arc::new(MemoryFiles::new(files))).unwrap();
    let mut game = RunnerGame::new(
        proj,
        RunnerOptions {
            headless: true,
            write_saves: true,
            save_file: Some(save_file.clone()),
            ..RunnerOptions::default()
        },
    )
    .unwrap();

    // 1. Seed Slot 0 at (2, 2) with `SLOT0_GUARD`.
    game.debug_place(2, 3, Direction::Up);
    step_frame(&mut game, GbButton::Up.bit_mask());
    while game.is_player_moving() {
        step_frame(&mut game, 0);
    }
    assert!(game.flag("SLOT0_GUARD"));
    assert!(game.save_to_slot(0));
    assert_eq!(game.active_save_slot(), 0);

    // 2. Switch active slot to Slot 1 first (so storyline completion autosaves
    //    target Slot 1 rather than Slot 0), then step onto (4, 4) to trigger
    //    `SLOT1_ACTIVE` and save to Slot 1.
    game.debug_place(4, 3, Direction::Down);
    assert!(game.save_to_slot(1));
    assert_eq!(game.active_save_slot(), 1);
    step_frame(&mut game, GbButton::Down.bit_mask());
    while game.is_player_moving() {
        step_frame(&mut game, 0);
    }
    assert!(game.flag("SLOT1_ACTIVE"));
    assert!(game.save_to_slot(1));
    assert_eq!(game.active_save_slot(), 1);
    let saved_slot1_json = game.export_save().expect("idle overworld must export save");

    // 3. Out-of-range `save_to_slot` (`SAVE_SLOTS` == 3, 99) MUST return `false`,
    //    leave `active_save_slot` == 1, and NOT wrap modulo 3 to overwrite Slot 0!
    assert!(!game.save_to_slot(dotzuki_runner::save::SAVE_SLOTS));
    assert!(!game.save_to_slot(99));
    assert_eq!(game.active_save_slot(), 1);
    let slot0_disk = dotzuki_runner::GameSave::load_slot(&save_file, 0).expect("slot 0 must exist");
    assert_eq!((slot0_disk.player.x, slot0_disk.player.y), (2, 2));
    assert_eq!(slot0_disk.flags.get("SLOT0_GUARD"), Some(&true));
    assert_ne!(slot0_disk.flags.get("SLOT1_ACTIVE"), Some(&true));

    // 4. Out-of-range `load_from_slot` (`SAVE_SLOTS` == 3, 99) MUST return `false`,
    //    leave `active_save_slot` == 1, and NOT wrap modulo 3 to load Slot 0!
    assert!(!game.load_from_slot(dotzuki_runner::save::SAVE_SLOTS));
    assert!(!game.load_from_slot(99));
    assert_eq!(game.active_save_slot(), 1);
    assert_eq!(
        (game.snapshot_save().player.x, game.snapshot_save().player.y),
        (4, 4)
    );
    assert!(game.flag("SLOT1_ACTIVE"));

    // 5. Step onto warp tile (3, 2) -> Forest so `WarpTransition` begins fading
    //    (after `current_tile_walk_frames()`, `snapshot_save().player == (3, 2)` so
    //    `actor.is_moving()` is false while `is_player_moving()` / `transition` is true
    //    on `Town`), then call `load_from_slot(0)`: the in-flight warp MUST be cancelled!
    game.debug_place(3, 3, Direction::Up);
    let walk_frames = game.current_tile_walk_frames();
    step_frame(&mut game, GbButton::Up.bit_mask());
    for _ in 1..walk_frames {
        step_frame(&mut game, 0);
    }
    assert_eq!(game.current_map_id(), Some("Town"));
    assert_eq!(
        (game.snapshot_save().player.x, game.snapshot_save().player.y),
        (3, 2),
        "tile step must have completed onto warp tile (3, 2)"
    );
    assert!(
        game.is_player_moving() && game.export_save().is_none(),
        "warp fade must be active immediately after stepping onto warp tile"
    );
    step_frame(&mut game, 0); // advance 1 frame deeper into fade-out
    assert_eq!(game.current_map_id(), Some("Town"));

    assert!(game.load_from_slot(0));
    assert_eq!(game.active_save_slot(), 0);
    assert!(
        !game.is_player_moving() && game.export_save().is_some(),
        "load_from_slot must clear active WarpTransition immediately"
    );
    for _ in 0..45 {
        step_frame(&mut game, 0);
    }
    assert_eq!(game.current_map_id(), Some("Town"));
    assert_eq!(
        (game.snapshot_save().player.x, game.snapshot_save().player.y),
        (2, 2)
    );

    // 6. Repeat mid-warp restore via `import_save(&saved_slot1_json)` to verify
    //    external save imports also cancel an active warp fade!
    game.debug_place(3, 3, Direction::Up);
    step_frame(&mut game, GbButton::Up.bit_mask());
    for _ in 1..walk_frames {
        step_frame(&mut game, 0);
    }
    assert_eq!(game.current_map_id(), Some("Town"));
    assert!(game.is_player_moving() && game.export_save().is_none());
    assert!(game.import_save(&saved_slot1_json));
    assert!(
        !game.is_player_moving() && game.export_save().is_some(),
        "import_save must clear active WarpTransition immediately"
    );
    for _ in 0..45 {
        step_frame(&mut game, 0);
    }
    assert_eq!(game.current_map_id(), Some("Town"));
    assert_eq!(
        (game.snapshot_save().player.x, game.snapshot_save().player.y),
        (4, 4)
    );
}

#[test]
fn autonomous_npc_spawn_save_reload_and_transparent_ambient_tint_override_round_trip() {
    let tmp = TestDir::new("auto-npc-spawn-and-zero-alpha-tint");
    let save_file = tmp.path().join(".dotzuki-save.json");
    let mut files = build_wild_test_files();
    files.insert(
        "data/maps/Town/objects.json".into(),
        serde_json::to_vec(&serde_json::json!({
            "ambientTint": "night",
            "npcs": [
                {
                    "id": 1,
                    "name": "Patroller",
                    "x": 2,
                    "y": 2,
                    "facing": "right",
                    "movement": "patrol",
                    "patrol": [[2, 2], [4, 2]],
                    "moveInterval": 12
                }
            ],
            "warps": []
        }))
        .unwrap(),
    );
    files.insert(
        "data/maps/Town/script.scene".into(),
        b"game_scene Town {\n  @storyline(\"suppress_tint\") {\n    @trigger(map = \"Town\", coord = [2, 2])\n    setAmbientTint(0, 0, 0, 0)\n    setFlag(\"SUPPRESSED_TINT\")\n  }\n}\n"
            .to_vec(),
    );

    let mem: Arc<dyn dotzuki_runner::ProjectFiles> = Arc::new(MemoryFiles::new(files));
    let mut game = RunnerGame::new(
        LoadedProject::load_with_files(Arc::clone(&mem)).unwrap(),
        RunnerOptions {
            headless: true,
            write_saves: true,
            save_file: Some(save_file.clone()),
            ..RunnerOptions::default()
        },
    )
    .unwrap();

    // Initially `Town` displays its declared `"night"` tint (`alpha > 0`).
    assert_eq!(game.ambient_tint(), Some(Rgba::new(0x10, 0x18, 0x48, 96)));

    // Place player out of the patrol lane at (2, 3) facing Up, let Patroller
    // walk away from its authored spawn `(2, 2)` toward `(4, 2)`, then walk
    // the player onto `(2, 2)` (triggering `setAmbientTint(0, 0, 0, 0)`).
    game.debug_place(2, 3, Direction::Up);
    for _ in 0..30 {
        step_frame(&mut game, 0);
    }
    step_frame(&mut game, GbButton::Up.bit_mask());
    while game.is_player_moving() {
        step_frame(&mut game, 0);
    }
    assert_eq!(
        (game.snapshot_save().player.x, game.snapshot_save().player.y),
        (2, 2),
        "player must occupy Patroller's authored spawn tile once Patroller moved away"
    );
    assert!(game.flag("SUPPRESSED_TINT"));
    assert_eq!(
        game.ambient_tint(),
        Some(Rgba::new(0, 0, 0, 0)),
        "setAmbientTint(0, 0, 0, 0) must suppress map tint"
    );
    assert!(
        !game.snapshot_save().npc_states.is_empty(),
        "moved autonomous NPC state must be captured in GameSave::npc_states"
    );

    let mut fb_before = FrameBuffer::new(
        dotzuki_engine::render_config::RenderConfig::new(320, 240),
        Rgba::BLACK,
    );
    game.draw(&mut fb_before);

    assert!(game.save_to_slot(0));
    let exported = game.export_save().expect("stable overworld save");

    // 1. Reload via `load_from_slot(0)`: player MUST remain at `(2, 2)` AND
    //    `ambient_tint()` MUST stay `Some(Rgba(0, 0, 0, 0))` (not revert to `"night"`!).
    let mut disk_loaded = RunnerGame::new(
        LoadedProject::load_with_files(Arc::clone(&mem)).unwrap(),
        RunnerOptions {
            headless: true,
            fresh: true,
            save_file: Some(save_file),
            ..RunnerOptions::default()
        },
    )
    .unwrap();
    assert!(disk_loaded.load_from_slot(0));
    assert_eq!(
        (
            disk_loaded.snapshot_save().player.x,
            disk_loaded.snapshot_save().player.y
        ),
        (2, 2),
        "loading save on autonomous NPC spawn tile must preserve player position"
    );
    assert_eq!(
        disk_loaded.ambient_tint(),
        Some(Rgba::new(0, 0, 0, 0)),
        "transparent ambient tint override must survive disk save load"
    );
    let mut fb_after = FrameBuffer::new(
        dotzuki_engine::render_config::RenderConfig::new(320, 240),
        Rgba::BLACK,
    );
    disk_loaded.draw(&mut fb_after);
    assert_eq!(
        fb_before.get_pixel(8, 8),
        fb_after.get_pixel(8, 8),
        "map corner pixel must remain untinted after loading zero-alpha ambient tint override"
    );

    // 2. Legacy save without `npcStates` where `player` is on `(2, 2)` (Patroller's
    //    authored spawn tile): restoring via `import_save` MUST displace the
    //    conflicting autonomous NPC and STILL preserve `player` at `(2, 2)`!
    let mut legacy_val: serde_json::Value = serde_json::from_str(&exported).unwrap();
    legacy_val.as_object_mut().unwrap().remove("npcStates");
    let legacy_json = serde_json::to_string(&legacy_val).unwrap();

    let mut legacy_loaded = RunnerGame::new(
        LoadedProject::load_with_files(mem).unwrap(),
        RunnerOptions {
            headless: true,
            fresh: true,
            ..RunnerOptions::default()
        },
    )
    .unwrap();
    assert!(legacy_loaded.import_save(&legacy_json));
    assert_eq!(
        (
            legacy_loaded.snapshot_save().player.x,
            legacy_loaded.snapshot_save().player.y
        ),
        (2, 2),
        "legacy save without npcStates must displace conflicting autonomous NPC rather than relocating player"
    );
    assert!(
        legacy_loaded
            .snapshot_save()
            .npc_states
            .iter()
            .all(|ns| (ns.x, ns.y) != (2, 2)),
        "displaced autonomous NPC must not overlap player at (2, 2)"
    );
    assert_eq!(legacy_loaded.ambient_tint(), Some(Rgba::new(0, 0, 0, 0)));
}

#[cfg(feature = "script-boa")]
#[test]
fn sight_encounter_selects_intro_route_before_arming_sight_flag_and_enforces_subroutine_depth_in_native_and_boa(
) {
    // 1. Sight-triggered NPC where `sightFlag = "MET_GUARD"` also gates the
    //    follow-up route `after = "MET_GUARD"`: the first automatic line-of-sight
    //    encounter MUST run `"guard_intro"` (NOT skip straight to `"guard_followup"`),
    //    and a subsequent manual talk MUST run `"guard_followup"`!
    {
        let mut files = build_wild_test_files();
        files.insert(
            "data/maps/Town/objects.json".into(),
            serde_json::to_vec(&serde_json::json!({
                "npcs": [
                    {
                        "id": 1,
                        "name": "Guard",
                        "x": 1,
                        "y": 3,
                        "facing": "right",
                        "talk": "guard_intro",
                        "sightRange": 3,
                        "sightFlag": "MET_GUARD"
                    }
                ],
                "warps": []
            }))
            .unwrap(),
        );
        files.insert(
            "data/maps/Town/script.scene".into(),
            br#"game_scene Town {
  @storyline("guard_intro") {
    setFlag("INTRO_RAN")
    @say("Guard") { "Halt! First time meeting you." }
  }
  @storyline("guard_followup") {
    @trigger(map = "Town", npc = "Guard", after = "MET_GUARD")
    setFlag("FOLLOWUP_RAN")
    @say("Guard") { "Good to see you again." }
  }
}
"#
            .to_vec(),
        );

        let proj = LoadedProject::load_with_files(Arc::new(MemoryFiles::new(files))).unwrap();
        let mut game = RunnerGame::new(
            proj,
            RunnerOptions {
                headless: true,
                ..RunnerOptions::default()
            },
        )
        .unwrap();

        game.debug_place(3, 3, Direction::Left);
        for _ in 0..50 {
            step_frame(&mut game, 0);
            if game.dialogue_text().is_some() {
                break;
            }
        }
        assert_eq!(
            game.dialogue_text(),
            Some("Guard: Halt! First time meeting you."),
            "first automatic sight encounter must run intro route before MET_GUARD unlocks after='MET_GUARD'"
        );
        assert!(game.flag("MET_GUARD"));
        assert!(game.flag("INTRO_RAN"));
        assert!(!game.flag("FOLLOWUP_RAN"));
        press_btn(&mut game, GbButton::A);
        assert_eq!(game.dialogue_text(), None);

        // Now Guard stands at (2, 3) adjacent to player at (3, 3), and `MET_GUARD` is set:
        // talking manually runs `guard_followup`!
        press_btn(&mut game, GbButton::A);
        assert_eq!(game.dialogue_text(), Some("Guard: Good to see you again."));
        assert!(game.flag("FOLLOWUP_RAN"));
    }

    // 2. Dialogue-yielding recursive `@storyline` terminates at depth 32 identically
    //    in BOTH Native and Boa (showing 31 lines and failing on the 32nd nested call,
    //    never recording the aborted recursive storyline as completed).
    for force_boa in [false, true] {
        let mut files = build_wild_test_files();
        let boa_block = if force_boa { "    @run {}\n" } else { "" };
        let script = format!(
            r#"game_scene Town {{
  @storyline("recurse") {{
    @trigger(map = "Town", coord = [2, 2])
{boa_block}    @say("Echo") {{ "tick" }}
    recurse()
    setFlag("UNREACHABLE_POST_RECURSE")
  }}
}}
"#
        );
        files.insert("data/maps/Town/script.scene".into(), script.into_bytes());
        let proj = LoadedProject::load_with_files(Arc::new(MemoryFiles::new(files))).unwrap();
        let mut game = RunnerGame::new(
            proj,
            RunnerOptions {
                headless: true,
                ..RunnerOptions::default()
            },
        )
        .unwrap();

        game.debug_place(2, 3, Direction::Up);
        step_frame(&mut game, GbButton::Up.bit_mask());
        while game.is_player_moving() {
            step_frame(&mut game, 0);
        }

        // Top-level frame (depth 1) + 31 nested calls (depths 2..=32) each yield 1 dialogue line = 32 lines total,
        // and dismissing the 32nd line attempts nested call #32 (`depth == 32 >= 32`), terminating with an error!
        let mut shown = 0usize;
        for _ in 0..80 {
            if game.dialogue_text().is_none() {
                break;
            }
            shown += 1;
            press_btn(&mut game, GbButton::A);
        }
        assert_eq!(
            shown, 32,
            "recursive storyline must terminate at MAX_CALL_DEPTH=32 in both backends (force_boa={force_boa})"
        );
        assert!(!game.flag("UNREACHABLE_POST_RECURSE"));
        assert!(
            !game
                .snapshot_save()
                .completed_storylines
                .contains("recurse"),
            "aborted recursive storyline must not mark completion (force_boa={force_boa})"
        );
    }
}

#[cfg(feature = "script-boa")]
#[test]
fn round36_title_and_transient_save_guards_touch_panel_portraits_gfx_reload_and_dsl_dunder_a_subroutine_calls(
) {
    // 1. Reject `save_to_slot` on Title Screen and during suspended `Mode::Text`
    //    (both disk and `external_saves`), while preserving mid-step Overworld
    //    origin-tile saves!
    {
        let tmp = TestDir::new("title-save-slot-guard");
        let save_file = tmp.path().join(".dotzuki-save.json");
        let mut files = build_wild_test_files();
        files.insert(
            ".dotzuki-editor.json".into(),
            serde_json::to_vec(&serde_json::json!({
                "name": "TitleSaveGuard",
                "dataRoot": "./data",
                "gfxRoot": "./gfx",
                "activities": [
                    { "id": "maps", "type": "map", "enabled": true, "config": { "mapsDir": "maps" } },
                    { "id": "scripts", "type": "script", "enabled": true, "config": { "scriptsDir": "maps" } }
                ],
                "game": {
                    "entryMap": "Town",
                    "titleScreen": true
                }
            }))
            .unwrap(),
        );
        // Add a 4×4 bright magenta portrait PNG (`gfx/portraits/aria.png`).
        let mut portrait_png = Vec::new();
        {
            use image::{ImageBuffer, RgbaImage};
            let img: RgbaImage = ImageBuffer::from_pixel(4, 4, image::Rgba([255, 0, 200, 255]));
            img.write_to(
                &mut std::io::Cursor::new(&mut portrait_png),
                image::ImageFormat::Png,
            )
            .unwrap();
        }
        files.insert("gfx/portraits/aria.png".into(), portrait_png);
        files.insert(
            "data/maps/Town/script.scene".into(),
            br#"game_scene Town {
  @storyline("speak_portrait") {
    @trigger(map = "Town", coord = [3, 2])
    @speaker("Aria", portrait = "aria") {
      "Touch panel portrait check!"
    }
    setFlag("AFTER_DIALOGUE")
  }
}
"#
            .to_vec(),
        );

        let sentinel_save = dotzuki_runner::GameSave {
            version: dotzuki_runner::save::SAVE_VERSION,
            map: Some("Town".into()),
            player: dotzuki_runner::save::PlayerSave {
                x: 4,
                y: 4,
                facing: "up".into(),
                level: 0,
            },
            heal_point: None,
            flags: HashMap::from([("KEEP_TITLE_PROGRESS".into(), true)]),
            lang: Some("en".into()),
            party: None,
            inventory: None,
            money: Some(999),
            party_roster: None,
            object_states: HashMap::new(),
            vars: HashMap::new(),
            mounted_ui: Vec::new(),
            completed_storylines: Default::default(),
            play_time_secs: 88,
            scripted_weather: None,
            scripted_ambient_tint: None,
            active_weather: None,
            active_ambient_tint: None,
            npc_states: Vec::new(),
        };
        sentinel_save.write_slot(&save_file, 0).unwrap();
        let sentinel_json = sentinel_save.to_json();

        let mem: Arc<dyn dotzuki_runner::ProjectFiles> = Arc::new(MemoryFiles::new(files));

        // 1a. Disk save mode on Title Screen: `save_to_slot(0)` MUST fail and preserve Slot 0!
        let mut disk_game = RunnerGame::new(
            LoadedProject::load_with_files(Arc::clone(&mem)).unwrap(),
            RunnerOptions {
                headless: true,
                write_saves: true,
                save_file: Some(save_file.clone()),
                ..RunnerOptions::default()
            },
        )
        .unwrap();
        assert!(disk_game.in_title_screen());
        assert!(
            !disk_game.save_to_slot(0),
            "save_to_slot must be rejected while Mode::Title is active"
        );
        let disk_after_title =
            dotzuki_runner::GameSave::load_slot(&save_file, 0).expect("slot 0 intact");
        assert_eq!(
            disk_after_title.flags.get("KEEP_TITLE_PROGRESS"),
            Some(&true)
        );
        assert_eq!(disk_after_title.money, Some(999));

        // 1b. External-saves mode on Title Screen: `save_to_slot(0)` MUST also fail
        //     and leave the staged `Continue` save intact!
        let mut ext_game = RunnerGame::new(
            LoadedProject::load_with_files(Arc::clone(&mem)).unwrap(),
            RunnerOptions {
                headless: true,
                external_saves: true,
                ..RunnerOptions::default()
            },
        )
        .unwrap();
        assert!(ext_game.boot_external_save(&sentinel_json));
        assert!(ext_game.in_title_screen());
        assert!(!ext_game.save_to_slot(0));
        // Selecting `Continue` (default cursor on occupied Slot 0) still loads `(4, 4)` + `KEEP_TITLE_PROGRESS`!
        press_btn(&mut ext_game, GbButton::A);
        assert!(!ext_game.in_title_screen());
        assert!(ext_game.flag("KEEP_TITLE_PROGRESS"));
        assert_eq!(
            (
                ext_game.snapshot_save().player.x,
                ext_game.snapshot_save().player.y
            ),
            (4, 4)
        );

        // 1c. Mid-step Overworld save records the origin tile `(4, 4)`.
        step_frame(&mut ext_game, GbButton::Left.bit_mask());
        assert!(ext_game.is_player_moving());
        assert!(
            ext_game.save_to_slot(0),
            "mid-step Mode::Overworld save_to_slot must remain allowed (origin tile)"
        );
        while ext_game.is_player_moving() {
            step_frame(&mut ext_game, 0);
        }

        // 2 & 6. Walk onto `(3, 2)` to suspend in `Mode::Text` with `portrait = "aria"`,
        //        verify `save_to_slot(0)` is rejected mid-dialogue, enable `touch_panel`,
        //        verify the portrait badge renders in the framebuffer AND survives `reload_cached_gfx()`!
        ext_game.enable_touch_panel();
        ext_game.debug_place(3, 3, Direction::Up);
        step_frame(&mut ext_game, GbButton::Up.bit_mask());
        while ext_game.is_player_moving() {
            step_frame(&mut ext_game, 0);
        }
        assert_eq!(ext_game.active_portrait(), Some("aria"));
        assert!(
            !ext_game.save_to_slot(0),
            "save_to_slot must be rejected while suspended in Mode::Text"
        );
        let panel_json: serde_json::Value =
            serde_json::from_str(ext_game.touch_panel(0).expect("touch dialogue panel")).unwrap();
        assert_eq!(panel_json["panel"]["kind"], "dialogue");

        let mut fb_touch = FrameBuffer::new(
            dotzuki_engine::render_config::RenderConfig::new(320, 240),
            Rgba::BLACK,
        );
        ext_game.draw(&mut fb_touch);
        assert_eq!(
            fb_touch.get_pixel(20, 210),
            Some(Rgba::new(255, 0, 200, 255)),
            "touch-panel mode must still render speaker portrait badge onto scene framebuffer"
        );

        // Invalidate & reload PNG caches mid-dialogue (`--watch` hot-reload path):
        // the active portrait must be re-resolved immediately instead of disappearing!
        ext_game.reload_cached_gfx();
        let mut fb_reloaded = FrameBuffer::new(
            dotzuki_engine::render_config::RenderConfig::new(320, 240),
            Rgba::BLACK,
        );
        ext_game.draw(&mut fb_reloaded);
        assert_eq!(
            fb_reloaded.get_pixel(20, 210),
            Some(Rgba::new(255, 0, 200, 255)),
            "active dialogue portrait must remain visible after reload_cached_gfx()"
        );
    }

    // 3. Authored DSL variable `__a` passed to and assigned from a storyline
    //    subroutine call must execute identically in Native and Boa without TDZ
    //    or const-reassignment errors!
    for force_boa in [false, true] {
        let mut files = build_wild_test_files();
        let boa_block = if force_boa { "    @run {}\n" } else { "" };
        let script = format!(
            r#"game_scene Town {{
  @variables {{
    calls = 0
  }}
  @storyline("helper") {{
{boa_block}    calls = calls + 1
  }}
  @storyline("entry") {{
    @trigger(map = "Town", coord = [2, 2])
    __a = 41
    helper(__a)
    __a = helper(__a)
    @if (calls == 2) {{
      setFlag("DUNDER_A_OK")
    }}
  }}
}}
"#
        );
        files.insert("data/maps/Town/script.scene".into(), script.into_bytes());
        let proj = LoadedProject::load_with_files(Arc::new(MemoryFiles::new(files))).unwrap();
        let mut game = RunnerGame::new(
            proj,
            RunnerOptions {
                headless: true,
                ..RunnerOptions::default()
            },
        )
        .unwrap();

        game.debug_place(2, 3, Direction::Up);
        step_frame(&mut game, GbButton::Up.bit_mask());
        while game.is_player_moving() {
            step_frame(&mut game, 0);
        }
        assert!(
            game.flag("DUNDER_A_OK"),
            "authored variable __a in subroutine argument and assignment target must succeed (force_boa={force_boa})"
        );
    }
}

#[cfg(feature = "script-boa")]
#[test]
fn round37_onload_with_routed_same_named_storyline_stationary_npc_save_clash_and_large_encounter_weights(
) {
    // 1. Genuine `@load` handler MUST still execute when the scene also defines
    //    a routed `@storyline("<Scene>OnLoad")` (e.g. bound to an NPC trigger),
    //    in both Native and Boa!
    for force_boa in [false, true] {
        let mut files = build_wild_test_files();
        let boa_block = if force_boa { "    @run {}\n" } else { "" };
        files.insert(
            "data/maps/Town/objects.json".into(),
            serde_json::to_vec(&serde_json::json!({
                "npcs": [
                    { "id": 1, "name": "Elder", "x": 3, "y": 2, "facing": "down" }
                ],
                "warps": []
            }))
            .unwrap(),
        );
        let script = format!(
            r#"game_scene Town {{
  @load {{
{boa_block}    setFlag("GENUINE_ONLOAD_RAN")
  }}
  @storyline("TownOnLoad") {{
    @trigger(map = "Town", npc = "Elder")
    setFlag("NPC_ONLOAD_STORY_RAN")
  }}
}}
"#
        );
        files.insert("data/maps/Town/script.scene".into(), script.into_bytes());
        let proj = LoadedProject::load_with_files(Arc::new(MemoryFiles::new(files))).unwrap();
        let mut game = RunnerGame::new(
            proj,
            RunnerOptions {
                headless: true,
                ..RunnerOptions::default()
            },
        )
        .unwrap();
        assert!(
            game.flag("GENUINE_ONLOAD_RAN"),
            "@load must fire even when @storyline(\"TownOnLoad\") has an explicit route (force_boa={force_boa})"
        );
        assert!(
            !game.flag("NPC_ONLOAD_STORY_RAN"),
            "routed NPC storyline TownOnLoad must not fire on map entry"
        );
        game.debug_place(3, 3, Direction::Up);
        press_btn(&mut game, GbButton::A);
        assert!(game.flag("NPC_ONLOAD_STORY_RAN"));
    }

    // 2. Restoring a save whose moved wandering NPC `(3, 2)` now collides with a
    //    newly placed stationary NPC `(3, 2)` (which has no entry in `npcStates`)
    //    MUST NOT overlap both visible NPCs on `(3, 2)`!
    {
        let mut files = build_wild_test_files();
        files.insert(
            "data/maps/Town/objects.json".into(),
            serde_json::to_vec(&serde_json::json!({
                "npcs": [
                    {
                        "id": 1,
                        "name": "Wanderer",
                        "x": 1,
                        "y": 1,
                        "facing": "right",
                        "movement": "patrol",
                        "patrol": [[1, 1], [3, 2]],
                        "moveInterval": 12,
                        "talk": "Wanderer line"
                    },
                    {
                        "id": 2,
                        "name": "StatueClerk",
                        "x": 3,
                        "y": 2,
                        "facing": "down",
                        "talk": "Clerk line"
                    }
                ],
                "warps": []
            }))
            .unwrap(),
        );
        let save_with_overlap = serde_json::json!({
            "version": 3,
            "map": "Town",
            "player": { "x": 3, "y": 3, "facing": "up" },
            "flags": {},
            "npcStates": [
                { "id": 1, "index": 0, "x": 3, "y": 2, "facing": "left", "patrolIdx": 1 }
            ]
        })
        .to_string();

        let proj = LoadedProject::load_with_files(Arc::new(MemoryFiles::new(files))).unwrap();
        let mut game = RunnerGame::new(
            proj,
            RunnerOptions {
                headless: true,
                ..RunnerOptions::default()
            },
        )
        .unwrap();
        assert!(game.import_save(&save_with_overlap));
        // Wanderer's saved `(3, 2)` clashed with stationary `StatueClerk` at `(3, 2)`,
        // so Wanderer fell back cleanly to its free authored spawn `(1, 1)` (no `npcStates` override at `(3, 2)`),
        // and both NPCs are independently interactable!
        assert!(
            game.snapshot_save()
                .npc_states
                .iter()
                .all(|ns| (ns.x, ns.y) != (3, 2)),
            "saved NPC must not overlap stationary unmatched NPC at (3, 2)"
        );
        press_btn(&mut game, GbButton::A);
        assert_eq!(game.dialogue_text(), Some("Clerk line"));
        press_btn(&mut game, GbButton::A);

        game.debug_place(1, 2, Direction::Up);
        press_btn(&mut game, GbButton::A);
        assert_eq!(game.dialogue_text(), Some("Wanderer line"));
    }

    // 3. Random encounter tables with `total > 256` (`[256, 1]`) and `u32::MAX`
    //    sums (`[u32::MAX, u32::MAX]`) sample the full range without `u32` overflow
    //    and keep rare entries reachable (`raw64 == u64::MAX` selects the tail entry),
    //    and `EncounterZone::contains` handles `x = 1, w = i32::MAX` without overflow!
    {
        let huge_zone = dotzuki_runner::map::EncounterZone {
            x: 1,
            y: 1,
            w: i32::MAX,
            h: i32::MAX,
            table: Vec::new(),
        };
        assert!(huge_zone.contains(1, 1));
        assert!(huge_zone.contains(i32::MAX, i32::MAX));
        assert!(!huge_zone.contains(0, 1));

        let mut files = build_wild_test_files();
        files.insert(
            "data/maps/Town/script.scene".into(),
            b"game_scene Town {\n  @storylines {}\n}\n".to_vec(),
        );
        files.insert(
            "data/monsters/rare_bat.json".into(),
            br#"{"id":"rare_bat","name":"RareBat","hp":20,"atk":6,"def":4,"spd":5,"mp":0,"exp":10,"skills":["slash"]}"#
                .to_vec(),
        );
        files.insert(
            "data/maps/Town/objects.json".into(),
            serde_json::to_vec(&serde_json::json!({
                "npcs": [],
                "warps": [],
                "encounters": {
                    "rate": 255,
                    "zones": [
                        {
                            "x": 0,
                            "y": 0,
                            "w": 6,
                            "h": 6,
                            "table": [
                                { "id": "slime", "weight": 256 },
                                { "id": "rare_bat", "weight": 1 }
                            ]
                        }
                    ]
                }
            }))
            .unwrap(),
        );
        // Roll byte `0 < 255` hits; 8 bytes of `0xFF` (`raw64 = u64::MAX`) maps to
        // `pick == 256`, selecting the weight-1 `rare_bat` entry!
        let proj =
            LoadedProject::load_with_files(Arc::new(MemoryFiles::new(files.clone()))).unwrap();
        let mut game = RunnerGame::new(
            proj,
            RunnerOptions {
                headless: true,
                rng_script: Some(vec![0, 255, 255, 255, 255, 255, 255, 255, 255, 50, 100, 1]),
                ..RunnerOptions::default()
            },
        )
        .unwrap();
        game.debug_place(2, 3, Direction::Up);
        step_frame(&mut game, GbButton::Up.bit_mask());
        while game.is_player_moving() {
            step_frame(&mut game, 0);
        }
        assert_eq!(
            game.battle().expect("battle armed").enemy().id,
            "rare_bat",
            "expected battle armed against weight-1 rare_bat tail entry"
        );
        // Also verify `[u32::MAX, u32::MAX]` never panics on `u32` sum overflow!
        files.insert(
            "data/maps/Town/objects.json".into(),
            serde_json::to_vec(&serde_json::json!({
                "npcs": [],
                "warps": [],
                "encounters": {
                    "rate": 255,
                    "zones": [
                        {
                            "x": 0,
                            "y": 0,
                            "w": 6,
                            "h": 6,
                            "table": [
                                { "id": "slime", "weight": u32::MAX },
                                { "id": "rare_bat", "weight": u32::MAX }
                            ]
                        }
                    ]
                }
            }))
            .unwrap(),
        );
        let proj_huge = LoadedProject::load_with_files(Arc::new(MemoryFiles::new(files))).unwrap();
        let mut game_huge = RunnerGame::new(
            proj_huge,
            RunnerOptions {
                headless: true,
                rng_script: Some(vec![0, 255, 255, 255, 255, 255, 255, 255, 255, 50, 100, 1]),
                ..RunnerOptions::default()
            },
        )
        .unwrap();
        game_huge.debug_place(2, 3, Direction::Up);
        step_frame(&mut game_huge, GbButton::Up.bit_mask());
        while game_huge.is_player_moving() {
            step_frame(&mut game_huge, 0);
        }
        assert_eq!(
            game_huge
                .battle()
                .expect("huge-weight battle armed")
                .enemy()
                .id,
            "rare_bat"
        );
    }
}

#[test]
fn round38_root_relative_map_discovery_ignores_non_map_dirs_and_deduplicates_overlapping_dsl_roots()
{
    let mut files = HashMap::new();
    files.insert(
        ".dotzuki-editor.json".into(),
        serde_json::to_vec(&serde_json::json!({
            "name": "RootRelativeProject",
            "dataRoot": ".",
            "activities": [
                { "id": "maps", "type": "map", "enabled": true, "config": { "mapsDir": "." } },
                { "id": "story", "type": "story", "enabled": true, "config": { "scenesDir": "." } }
            ],
            "game": {
                "scenesDir": "."
            },
            "shop": {
                "currency": "G",
                "startMoney": 100
            }
        }))
        .unwrap(),
    );
    files.insert(
        "assets/scenes/helper.scene".into(),
        b"game_scene Helper {\n  @storyline(\"noop\") { setFlag(\"HELPER_LOADED\") }\n}\n".to_vec(),
    );
    files.insert("Town/map.tmx.json".into(), simple_tmx(6, 6, None, false));
    files.insert("Town/tileset.png".into(), flat_tileset_png());
    files.insert(
        "Town/script.scene".into(),
        b"game_scene Town {\n  @storyline(\"welcome_bonus\") {\n    @trigger(map = \"Town\", on_enter = true)\n    giveMoney(50)\n  }\n}\n"
            .to_vec(),
    );

    let proj = LoadedProject::load_with_files(Arc::new(MemoryFiles::new(files))).unwrap();
    assert_eq!(
        proj.map_ids(),
        vec!["Town".to_string()],
        "root-relative map_ids() must ignore non-map subdirectories like assets/"
    );
    assert_eq!(
        proj.routes().len(),
        1,
        "overlapping DSL directories must deduplicate Town/script.scene routes"
    );

    let game = RunnerGame::new(
        proj,
        RunnerOptions {
            headless: true,
            ..RunnerOptions::default()
        },
    )
    .unwrap();
    assert_eq!(game.current_map_id(), Some("Town"));
    assert_eq!(
        game.snapshot_save().money,
        Some(150),
        "on_enter route must execute once (100 + 50 = 150), not twice"
    );

    let mut mapless_files = HashMap::new();
    mapless_files.insert(
        ".dotzuki-editor.json".into(),
        serde_json::to_vec(&serde_json::json!({
            "name": "RootRelativeDialogueOnly",
            "dataRoot": ".",
            "activities": [
                { "id": "maps", "type": "map", "enabled": true, "config": { "mapsDir": "." } }
            ],
            "game": {
                "scenesDir": "assets/scenes"
            }
        }))
        .unwrap(),
    );
    mapless_files.insert(
        "assets/scenes/main.scene".into(),
        b"game_scene Main {\n  @storylines {\n    @say(\"Narrator\") { \"Hello mapless root!\" }\n  }\n}\n"
            .to_vec(),
    );
    let mapless_proj =
        LoadedProject::load_with_files(Arc::new(MemoryFiles::new(mapless_files))).unwrap();
    assert!(mapless_proj.map_ids().is_empty());
    let mapless_game = RunnerGame::new(
        mapless_proj,
        RunnerOptions {
            headless: true,
            ..RunnerOptions::default()
        },
    )
    .unwrap();
    assert_eq!(
        mapless_game.dialogue_text(),
        Some("Narrator: Hello mapless root!")
    );
}

#[cfg(feature = "script-boa")]
#[test]
fn round39_dialogue_only_slot_load_autosave_mid_step_menu_export_and_npc_sprite_hot_reload() {
    // 1. Dialogue-only project with `write_saves: true`: loading Slot 1 whose
    //    `main` completes synchronously MUST autosave into Slot 1 (and report
    //    `active_save_slot() == 1`) instead of overwriting Slot 0!
    for force_boa in [false, true] {
        let tmp = TestDir::new("round39-dialogue-slot-autosave");
        let save_base = tmp.path().join(".dotzuki-save.json");
        let mut mapless = HashMap::new();
        mapless.insert(
            ".dotzuki-editor.json".into(),
            serde_json::to_vec(&serde_json::json!({
                "name": "DialogueSlotAutosave",
                "dataRoot": "data",
                "game": {
                    "scenesDir": "assets/scenes",
                    "entryScene": "main"
                }
            }))
            .unwrap(),
        );
        let boa_block = if force_boa {
            "    @run { /* force Boa backend */ }\n"
        } else {
            ""
        };
        let scene_src = format!(
            "game_scene Main {{\n  @storyline(\"main\") {{\n{boa_block}    @if (getFlag(\"FAST_COMPLETE\")) {{\n      setFlag(\"COMPLETED_IN_LOADED_SLOT\")\n    }} @else {{\n      @say(\"Narrator\") {{ \"Slot 0 intro.\" }}\n    }}\n  }}\n}}\n"
        );
        mapless.insert("assets/scenes/main.scene".into(), scene_src.into_bytes());

        let proj = LoadedProject::load_with_files(Arc::new(MemoryFiles::new(mapless))).unwrap();
        let mut game = RunnerGame::new(
            proj,
            RunnerOptions {
                headless: true,
                fresh: true,
                write_saves: true,
                save_file: Some(save_base.clone()),
                ..RunnerOptions::default()
            },
        )
        .unwrap();
        assert_eq!(game.active_save_slot(), 0);
        assert_eq!(game.dialogue_text(), Some("Narrator: Slot 0 intro."));

        // Seed Slot 0 (`SLOT0_SENTINEL = true`, `FAST_COMPLETE` absent) and
        // Slot 1 (`FAST_COMPLETE = true`) on disk from a clean snapshot.
        let mut slot0_save = game.snapshot_save();
        slot0_save.flags.insert("SLOT0_SENTINEL".into(), true);
        slot0_save.write_slot(&save_base, 0).unwrap();

        let mut slot1_save = game.snapshot_save();
        slot1_save.flags.insert("FAST_COMPLETE".into(), true);
        slot1_save.write_slot(&save_base, 1).unwrap();

        // Load Slot 1: `main` runs synchronously inside `resume_from` and sets
        // `COMPLETED_IN_LOADED_SLOT`, triggering `finish_scene` -> `write_save()`.
        assert!(game.load_from_slot(1));
        assert_eq!(game.active_save_slot(), 1);
        assert_eq!(game.dialogue_text(), None);
        assert!(game.flag("COMPLETED_IN_LOADED_SLOT"));

        let disk_slot0 = dotzuki_runner::GameSave::load_slot(&save_base, 0).expect("slot 0 intact");
        assert_eq!(disk_slot0.flags.get("SLOT0_SENTINEL"), Some(&true));
        assert_eq!(
            disk_slot0.flags.get("COMPLETED_IN_LOADED_SLOT"),
            None,
            "loading slot 1 must NEVER overwrite slot 0 on synchronous completion (force_boa={force_boa})"
        );

        let disk_slot1 =
            dotzuki_runner::GameSave::load_slot(&save_base, 1).expect("slot 1 updated");
        assert_eq!(disk_slot1.flags.get("FAST_COMPLETE"), Some(&true));
        assert_eq!(
            disk_slot1.flags.get("COMPLETED_IN_LOADED_SLOT"),
            Some(&true),
            "synchronous completion during load_from_slot(1) must autosave to slot 1 (force_boa={force_boa})"
        );
    }

    // 2. Mid-step overworld & pause menu (`Mode::Overworld` / `Mode::Menu` while `actor.is_moving()`):
    //    `export_save()` snaps to the step's settled origin tile `(2, 3)` both during
    //    ordinary mid-step walking (supporting web/mobile/WeChat `TouchEnd` autosaves)
    //    and while paused in `Mode::Menu` (preserving menu mutations!), advancing to
    //    `(3, 3)` only once the step settles.
    {
        let mut files = build_wild_test_files();
        files.insert(
            "data/maps/Town/script.scene".into(),
            b"game_scene Town {\n}\n".to_vec(),
        );
        let proj = LoadedProject::load_with_files(Arc::new(MemoryFiles::new(files))).unwrap();
        let mut game = RunnerGame::new(
            proj,
            RunnerOptions {
                headless: true,
                external_saves: true,
                ..RunnerOptions::default()
            },
        )
        .unwrap();
        game.debug_place(2, 3, Direction::Right);
        assert!(game.export_save().is_some());

        // Begin walking Right from (2, 3) toward (3, 3), advancing 1 frame so we remain mid-step.
        step_frame(&mut game, GbButton::Right.bit_mask());
        assert!(game.is_player_moving());
        let mid_walk_parsed =
            dotzuki_runner::GameSave::from_json(&game.export_save().unwrap()).unwrap();
        assert_eq!(
            (mid_walk_parsed.player.x, mid_walk_parsed.player.y),
            (2, 3),
            "ordinary mid-step overworld export_save must snap to settled origin tile (2, 3)"
        );

        // Open Start menu mid-step, and mutate persistent state while paused (e.g. via Bag or set_var).
        press_btn(&mut game, GbButton::Start);
        assert!(
            game.is_player_moving(),
            "actor remains frozen mid-step under pause menu"
        );
        game.set_var("menu_edit", dotzuki_runner::save::SaveVar::Number(77.0));

        let mid_menu_json = game
            .export_save()
            .expect("pause menu opened mid-step MUST allow external save export");
        let parsed = dotzuki_runner::GameSave::from_json(&mid_menu_json).unwrap();
        assert_eq!(
            (parsed.player.x, parsed.player.y),
            (2, 3),
            "mid-step menu save must record step origin tile (2, 3)"
        );
        assert_eq!(
            parsed.vars.get("menu_edit"),
            Some(&dotzuki_runner::save::SaveVar::Number(77.0))
        );

        // Closing the menu with B resumes the frozen mid-step walk (still snapped to (2, 3) until arrival).
        press_btn(&mut game, GbButton::B);
        if game.is_player_moving() {
            let resumed_parsed =
                dotzuki_runner::GameSave::from_json(&game.export_save().unwrap()).unwrap();
            assert_eq!((resumed_parsed.player.x, resumed_parsed.player.y), (2, 3));
            while game.is_player_moving() {
                step_frame(&mut game, 0);
            }
        }
        let settled = dotzuki_runner::GameSave::from_json(&game.export_save().unwrap()).unwrap();
        assert_eq!((settled.player.x, settled.player.y), (3, 3));
    }

    // 3. `reload_cached_gfx()` refreshes `npc_sprites` for the current map
    //    immediately without resetting live autonomous NPC positions!
    {
        struct MutableFiles(std::sync::RwLock<HashMap<String, Vec<u8>>>);
        impl dotzuki_runner::ProjectFiles for MutableFiles {
            fn read(&self, path: &str) -> anyhow::Result<Vec<u8>> {
                let norm = path.trim_start_matches("./").trim_start_matches('/');
                self.0
                    .read()
                    .unwrap()
                    .get(norm)
                    .cloned()
                    .ok_or_else(|| anyhow::anyhow!("missing {norm}"))
            }
            fn list(&self, prefix: &str) -> Vec<String> {
                let norm = prefix
                    .trim_start_matches("./")
                    .trim_start_matches('/')
                    .trim_end_matches('/');
                let map = self.0.read().unwrap();
                let mut out: Vec<String> = map
                    .keys()
                    .filter(|k| {
                        norm.is_empty()
                            || *k == norm
                            || k.strip_prefix(norm)
                                .is_some_and(|rest| rest.starts_with('/'))
                    })
                    .cloned()
                    .collect();
                out.sort();
                out
            }
        }

        let mut files = build_wild_test_files();
        files.insert(
            "data/maps/Town/script.scene".into(),
            b"game_scene Town {\n}\n".to_vec(),
        );
        files.insert(
            "data/maps/Town/objects.json".into(),
            serde_json::to_vec(&serde_json::json!({
                "npcs": [
                    {
                        "id": 1,
                        "name": "Patroller",
                        "x": 2,
                        "y": 2,
                        "facing": "right",
                        "sprite": "patroller",
                        "movement": "patrol",
                        "patrol": [[2, 2], [4, 2]],
                        "moveInterval": 10
                    }
                ],
                "warps": []
            }))
            .unwrap(),
        );
        // Initial patroller sheet (48×64 3×4 frames of solid bright magenta [250, 10, 220, 255]).
        files.insert(
            "gfx/overworld/patroller.png".into(),
            png_bytes(48, 64, |_, _| [250, 10, 220, 255]),
        );

        let shared = Arc::new(MutableFiles(std::sync::RwLock::new(files)));
        let proj = LoadedProject::load_with_files(shared.clone()).unwrap();
        let mut game = RunnerGame::new(
            proj,
            RunnerOptions {
                headless: true,
                ..RunnerOptions::default()
            },
        )
        .unwrap();
        game.debug_place(1, 4, Direction::Down);

        // Step frames until Patroller walks off its spawn tile (2, 2) to a new tile!
        for _ in 0..40 {
            step_frame(&mut game, 0);
        }
        let moved_npcs = game.snapshot_save().npc_states;
        assert_eq!(moved_npcs.len(), 1);
        let live_pos = (moved_npcs[0].x, moved_npcs[0].y);
        assert_ne!(
            live_pos,
            (2, 2),
            "patroller must have walked off spawn (2, 2)"
        );

        let count_color = |fb: &FrameBuffer, target: Rgba| -> usize {
            fb.data
                .chunks_exact(4)
                .filter(|px| px[0] == target.r && px[1] == target.g && px[2] == target.b)
                .count()
        };
        let magenta = Rgba::rgb(250, 10, 220);
        let cyan = Rgba::rgb(10, 240, 250);

        let mut fb1 = FrameBuffer::new(
            dotzuki_engine::render_config::RenderConfig::new(320, 240),
            Rgba::BLACK,
        );
        game.draw(&mut fb1);
        assert!(
            count_color(&fb1, magenta) >= 64,
            "initial NPC sprite must render magenta pixels"
        );
        assert_eq!(count_color(&fb1, cyan), 0);

        // Hot-edit `gfx/overworld/patroller.png` to solid bright cyan [10, 240, 250, 255]
        // and call `reload_cached_gfx()`: rendered frame MUST immediately switch to cyan
        // AND keep Patroller at `live_pos`!
        shared.0.write().unwrap().insert(
            "gfx/overworld/patroller.png".into(),
            png_bytes(48, 64, |_, _| [10, 240, 250, 255]),
        );
        game.reload_cached_gfx();

        let after_npcs = game.snapshot_save().npc_states;
        assert_eq!(after_npcs.len(), 1);
        assert_eq!(
            (after_npcs[0].x, after_npcs[0].y),
            live_pos,
            "reload_cached_gfx must preserve live NPC position without resetting to spawn"
        );

        let mut fb2 = FrameBuffer::new(
            dotzuki_engine::render_config::RenderConfig::new(320, 240),
            Rgba::BLACK,
        );
        game.draw(&mut fb2);
        assert_eq!(
            count_color(&fb2, magenta),
            0,
            "stale magenta NPC sprite must be evicted on reload_cached_gfx"
        );
        assert!(
            count_color(&fb2, cyan) >= 64,
            "updated cyan NPC sprite must render immediately on current map"
        );
    }
}

#[test]
fn round40_context_aware_after_chain_depth_and_narrow_viewport_whiteout_pagination() {
    // 1. Context-aware `after_chain_depth_for_route`:
    //    - `Alpha` (compiled alphabetically BEFORE `Town`!) declares `@storyline("intro")`
    //      at the end of a 3-step `after` chain (`alpha_0` -> `alpha_1` -> `alpha_2` -> `intro`, depth 3).
    //    - `Town` declares:
    //      - `@storyline("intro")` on `Guide` with NO `after` (depth 0), PLUS an unrelated
    //        second `@trigger` on `Town` `on_enter` gated behind `UNMET_DEEP_CHAIN`!
    //      - `@storyline("after_intro")` on `Elder` with `after = "intro"` (true depth on `Town` = 1)
    //      - `@storyline("quest_step1")` on `Elder` with `after = "after_intro"` (depth 2)
    //      - `@storyline("quest_step2")` on `Elder` with `after = "quest_step1"` (depth 3 — wait:
    //        let's test an equal-priority sibling branch on `Elder` connected via `intro` -> `quest_step1`
    //        vs a second map's `intro`, OR on `Town` `on_enter` routes where conflict checker allows
    //        independent `after` chains!).
    {
        let mut files = build_wild_test_files();
        files.insert(
            "data/maps/Alpha/map.tmx.json".into(),
            simple_tmx(6, 6, None, false),
        );
        files.insert("data/maps/Alpha/tileset.png".into(), flat_tileset_png());
        files.insert(
            "data/maps/Alpha/script.scene".into(),
            br#"game_scene Alpha {
  @storyline("a1") {
    @trigger(map = "Alpha", on_enter = true, after = "ALPHA_FLAG_0")
    setFlag("A1")
  }
  @storyline("a2") {
    @trigger(map = "Alpha", on_enter = true, after = "a1")
    setFlag("A2")
  }
  @storyline("intro") {
    @trigger(map = "Alpha", on_enter = true, after = "a2")
    setFlag("ALPHA_INTRO")
  }
}
"#
            .to_vec(),
        );
        files.insert(
            "data/maps/Town/objects.json".into(),
            serde_json::to_vec(&serde_json::json!({
                "npcs": [
                    { "id": 1, "name": "Guide", "x": 2, "y": 2, "facing": "down" }
                ],
                "warps": []
            }))
            .unwrap(),
        );
        // On `Town`:
        // - `intro` has TWO triggers: an unmet `on_enter` trigger gated by `a2` (depth 3 if followed!)
        //   and an unconditional `npc = "Guide"` trigger (`after = None`, depth 0).
        // - Two coordinate triggers sit on tile (3, 3) at equal default priority (0):
        //   - `from_intro`: `coord = [3, 3], after = "intro"` (true depth on `Town` = 1)
        //   - `from_two_step`: `coord = [3, 3], after = "step_one"` where `step_one` has
        //     `coord = [4, 3], after = "SEED_FLAG"` (true depth = 2!).
        // Both `Town::intro` (via Guide) and `Town::step_one` (via stepping on (4, 3)) complete!
        // Stepping onto (3, 3) MUST fire `from_two_step` (depth 2) FIRST rather than letting
        // `from_intro` inherit `Alpha::intro`'s depth 3 or `intro`'s unmet `on_enter` trigger!
        files.insert(
            "data/maps/Town/script.scene".into(),
            br#"game_scene Town {
  @storyline("seed") {
    @trigger(map = "Town", coord = [1, 3])
    setFlag("SEED_FLAG")
  }

  @storyline("intro") {
    @trigger(map = "Town", on_enter = true, after = "a2")
    @trigger(map = "Town", npc = "Guide")
    setFlag("TOWN_INTRO_DONE")
  }

  @storyline("step_one") {
    @trigger(map = "Town", coord = [4, 3], after = "SEED_FLAG")
    setFlag("STEP_ONE_DONE")
  }

  @storyline("from_intro") {
    @trigger(map = "Town", coord = [3, 3], after = "intro")
    @say("Narrator") { "Wrong: shallow intro won!" }
  }

  @storyline("from_two_step") {
    @trigger(map = "Town", coord = [3, 3], after = "step_one")
    @say("Narrator") { "Right: two-step chain won!" }
  }
}
"#
            .to_vec(),
        );

        let proj = LoadedProject::load_with_files(Arc::new(MemoryFiles::new(files))).unwrap();
        let mut game = RunnerGame::new(
            proj,
            RunnerOptions {
                headless: true,
                ..RunnerOptions::default()
            },
        )
        .unwrap();

        // 1) Talk to Guide at (2, 2) from (2, 3) facing Up -> completes `Town::intro` (at depth 0).
        game.debug_place(2, 3, Direction::Up);
        press_btn(&mut game, GbButton::A);
        assert!(game.flag("TOWN_INTRO_DONE"));

        // 2) Step onto (1, 3) -> sets `SEED_FLAG`, then step onto (4, 3) -> completes `step_one` (depth 1).
        game.debug_place(2, 3, Direction::Left);
        step_frame(&mut game, GbButton::Left.bit_mask());
        while game.is_player_moving() {
            step_frame(&mut game, 0);
        }
        assert!(game.flag("SEED_FLAG"));

        game.debug_place(3, 4, Direction::Right);
        step_frame(&mut game, GbButton::Right.bit_mask());
        while game.is_player_moving() {
            step_frame(&mut game, 0);
        }
        step_frame(&mut game, GbButton::Up.bit_mask());
        while game.is_player_moving() {
            step_frame(&mut game, 0);
        }
        assert!(game.flag("STEP_ONE_DONE"));

        // 3) Step Left from (4, 3) onto (3, 3): `from_two_step` (depth 2) MUST beat `from_intro` (depth 1)!
        step_frame(&mut game, GbButton::Left.bit_mask());
        while game.is_player_moving() {
            step_frame(&mut game, 0);
        }
        assert_eq!(
            game.dialogue_text(),
            Some("Narrator: Right: two-step chain won!")
        );
    }

    // 2. Narrow viewport (`160×144`) whiteout pagination:
    //    On a 160px-wide screen, `"Archmage Bartholomew Alexandria collapsed…"`
    //    wraps to >2 lines (3+ lines across 2 pages), whereas at 320px it fits on 1 page!
    //    Verify losing a battle enters `Whiteout`, requires TWO `A` presses after blackout
    //    to dismiss all pages, and only respawns/heals after the final page!
    {
        let mut files = build_wild_test_files();
        let mut manifest: serde_json::Value =
            serde_json::from_slice(&files[".dotzuki-editor.json"]).unwrap();
        manifest["game"]["screenWidth"] = serde_json::json!(160);
        manifest["game"]["screenHeight"] = serde_json::json!(144);
        files.insert(
            ".dotzuki-editor.json".into(),
            serde_json::to_vec(&manifest).unwrap(),
        );
        files.insert(
            "data/heroes/aria.json".into(),
            serde_json::to_vec(&serde_json::json!({
                "id": "aria",
                "name": "Grand Archmage Bartholomew of Northern Alexandria",
                "hp": 1,
                "atk": 1,
                "def": 1,
                "spd": 1,
                "skills": ["slash"]
            }))
            .unwrap(),
        );
        files.insert(
            "data/monsters/boss.json".into(),
            serde_json::to_vec(&serde_json::json!({
                "id": "boss",
                "name": "Titan",
                "hp": 999,
                "atk": 999,
                "def": 99,
                "spd": 250,
                "skills": ["slash"]
            }))
            .unwrap(),
        );
        files.insert(
            "data/maps/Town/script.scene".into(),
            b"game_scene Town {\n  @storyline(\"doom\") {\n    @trigger(map = \"Town\", coord = [3, 3])\n    res = startWildBattle(\"boss\", 50)\n  }\n}\n"
                .to_vec(),
        );

        let proj = LoadedProject::load_with_files(Arc::new(MemoryFiles::new(files))).unwrap();
        let mut game = RunnerGame::new(
            proj,
            RunnerOptions {
                headless: true,
                rng_seed: Some(1),
                ..RunnerOptions::default()
            },
        )
        .unwrap();
        assert_eq!(game.screen_size(), (160, 144));

        // Walk onto (3, 3) to start the unwinnable battle against Titan.
        game.debug_place(2, 3, Direction::Right);
        step_frame(&mut game, GbButton::Right.bit_mask());
        while game.is_player_moving() {
            step_frame(&mut game, 0);
        }
        assert!(game.battle().is_some());

        // Drive battle until Hero faints and battle ends into Whiteout.
        for _ in 0..80 {
            if game.battle().is_none() {
                break;
            }
            press_btn(&mut game, GbButton::A);
        }
        assert!(game.battle().is_none(), "battle must conclude in loss");

        // Advance past the 30-frame whiteout blackout so page 1 of the whiteout textbox is active.
        for _ in 0..35 {
            step_frame(&mut game, 0);
        }
        // While still in `Mode::Whiteout`, `export_save()` is `None` (preventing
        // debug-drawer / WASM saves from interrupting mandatory recovery), and
        // party HP has NOT healed yet (hp == 0)!
        assert_eq!(
            game.export_save(),
            None,
            "Mode::Whiteout must not export a save before mandatory recovery finishes"
        );
        assert_eq!(
            game.snapshot_save().party.as_ref().unwrap()[0].hp,
            0,
            "party must not heal until all whiteout pages are dismissed"
        );

        // First `A` press advances from page 1 to page 2 of `"Archmage Bartholomew Alexandria collapsed…"`
        // at 160px width — MUST NOT exit whiteout yet!
        press_btn(&mut game, GbButton::A);
        assert_eq!(
            game.snapshot_save().party.as_ref().unwrap()[0].hp,
            0,
            "narrow 160px whiteout message must span >=2 pages instead of truncating on page 1"
        );

        // Dismiss remaining page(s): now whiteout finishes and heals Hero back to full HP (1)!
        for _ in 0..4 {
            press_btn(&mut game, GbButton::A);
            if game.snapshot_save().party.as_ref().unwrap()[0].hp > 0 {
                break;
            }
        }
        assert_eq!(
            game.snapshot_save().party.as_ref().unwrap()[0].hp,
            1,
            "dismissing final whiteout page must heal party and respawn"
        );
    }
}

#[test]
fn round41_hot_reload_cancels_deleted_or_reordered_npc_approach_and_memoizes_deep_branching_triggers(
) {
    // 1. Hot-reload (`reload_current_map`) during an active `Mode::Approach`
    //    when the approaching NPC is DELETED or REORDERED in `objects.json`:
    //    MUST NOT panic or activate a bystander NPC at the old index, and MUST
    //    roll back the uncommitted `sightFlag`!
    {
        struct MutableFiles(std::sync::RwLock<HashMap<String, Vec<u8>>>);
        impl dotzuki_runner::ProjectFiles for MutableFiles {
            fn read(&self, path: &str) -> anyhow::Result<Vec<u8>> {
                let norm = path.trim_start_matches("./").trim_start_matches('/');
                self.0
                    .read()
                    .unwrap()
                    .get(norm)
                    .cloned()
                    .ok_or_else(|| anyhow::anyhow!("missing {norm}"))
            }
            fn list(&self, prefix: &str) -> Vec<String> {
                let norm = prefix
                    .trim_start_matches("./")
                    .trim_start_matches('/')
                    .trim_end_matches('/');
                let map = self.0.read().unwrap();
                let mut out: Vec<String> = map
                    .keys()
                    .filter(|k| {
                        norm.is_empty()
                            || *k == norm
                            || k.strip_prefix(norm)
                                .is_some_and(|rest| rest.starts_with('/'))
                    })
                    .cloned()
                    .collect();
                out.sort();
                out
            }
        }

        let mut files = build_wild_test_files();
        files.insert(
            "data/maps/Town/objects.json".into(),
            serde_json::to_vec(&serde_json::json!({
                "npcs": [
                    {
                        "id": 1,
                        "name": "Scout",
                        "x": 1,
                        "y": 3,
                        "facing": "right",
                        "sightRange": 3,
                        "sightFlag": "SCOUT_SPOTTED",
                        "talk": "Scout spotted you!"
                    },
                    {
                        "id": 2,
                        "name": "Bystander",
                        "x": 4,
                        "y": 1,
                        "facing": "down",
                        "talk": "Bystander wrong dialogue!"
                    }
                ],
                "warps": []
            }))
            .unwrap(),
        );
        files.insert(
            "data/maps/Town/script.scene".into(),
            b"game_scene Town {\n}\n".to_vec(),
        );

        let shared = Arc::new(MutableFiles(std::sync::RwLock::new(files)));
        let proj = LoadedProject::load_with_files(shared.clone()).unwrap();
        let mut game = RunnerGame::new(
            proj,
            RunnerOptions {
                headless: true,
                ..RunnerOptions::default()
            },
        )
        .unwrap();

        // Place player in Scout's line of sight at (3, 3) and step 2 frames so
        // `Mode::Approach` is active mid-`"!"`-alert (`SCOUT_SPOTTED` provisionally true).
        game.debug_place(3, 3, Direction::Left);
        step_frame(&mut game, 0);
        step_frame(&mut game, 0);
        assert!(game.flag("SCOUT_SPOTTED"));

        // Case A: Delete `Scout` AND leave `Bystander` at index 0 (or delete all NPCs)!
        // First test reordering where `Bystander` moves to index 0 and `Scout` is moved out of sight:
        shared.0.write().unwrap().insert(
            "data/maps/Town/objects.json".into(),
            serde_json::to_vec(&serde_json::json!({
                "npcs": [
                    {
                        "id": 2,
                        "name": "Bystander",
                        "x": 4,
                        "y": 1,
                        "facing": "down",
                        "talk": "Bystander wrong dialogue!"
                    },
                    {
                        "id": 1,
                        "name": "Scout",
                        "x": 1,
                        "y": 1,
                        "facing": "up",
                        "sightRange": 3,
                        "sightFlag": "SCOUT_SPOTTED",
                        "talk": "Scout spotted you!"
                    }
                ],
                "warps": []
            }))
            .unwrap(),
        );
        assert!(game.reload_current_map());
        assert!(
            !game.flag("SCOUT_SPOTTED"),
            "hot-reloading map mid-approach must roll back uncommitted sightFlag"
        );
        for _ in 0..45 {
            step_frame(&mut game, 0);
        }
        assert_eq!(
            game.dialogue_text(),
            None,
            "cancelled approach must not talk to Bystander now occupying index 0"
        );

        // Case B: Re-arm `Scout` back at (1, 3) -> enter `Mode::Approach` -> delete ALL NPCs -> reload!
        shared.0.write().unwrap().insert(
            "data/maps/Town/objects.json".into(),
            serde_json::to_vec(&serde_json::json!({
                "npcs": [
                    {
                        "id": 1,
                        "name": "Scout",
                        "x": 1,
                        "y": 3,
                        "facing": "right",
                        "sightRange": 3,
                        "sightFlag": "SCOUT_SPOTTED",
                        "talk": "Scout spotted you!"
                    }
                ],
                "warps": []
            }))
            .unwrap(),
        );
        assert!(game.reload_current_map());
        step_frame(&mut game, 0);
        assert!(game.flag("SCOUT_SPOTTED"));

        shared.0.write().unwrap().insert(
            "data/maps/Town/objects.json".into(),
            serde_json::to_vec(&serde_json::json!({
                "npcs": [],
                "warps": []
            }))
            .unwrap(),
        );
        assert!(game.reload_current_map());
        assert!(!game.flag("SCOUT_SPOTTED"));
        for _ in 0..45 {
            step_frame(&mut game, 0);
        }
        assert_eq!(game.dialogue_text(), None);
    }

    // 2. Branching trigger-chain memoization (`AfterDepthResolver`):
    //    Construct a 28-level diamond chain (`stage_0` .. `stage_27`), where EVERY
    //    storyline `stage_k` (`k >= 1`) declares TWO eligible `@trigger`s on `(Town, Guide)`
    //    pointing to `stage_{k-1}` (via two parallel storylines `a_{k}` and `b_{k}` or two
    //    triggers on `stage_k`), creating `2^28 = 268,435,456` paths if unmemoized!
    //    Verify interaction dispatch completes in linear time (< 500ms even in debug builds)
    //    and selects the deepest link `stage_27`!
    {
        let mut files = build_wild_test_files();
        files.insert(
            "data/maps/Town/objects.json".into(),
            serde_json::to_vec(&serde_json::json!({
                "npcs": [
                    { "id": 1, "name": "Guide", "x": 2, "y": 2, "facing": "down" },
                    { "id": 2, "name": "Helper", "x": 3, "y": 2, "facing": "down" }
                ],
                "warps": []
            }))
            .unwrap(),
        );
        let mut scene = String::from("game_scene Town {\n");
        scene.push_str(
            "  @storyline(\"stage_0\") {\n    @trigger(map = \"Town\", npc = \"Guide\")\n    @trigger(map = \"Town\", npc = \"Guide\")\n    @say(\"Guide\") { \"Stage 0\" }\n  }\n",
        );
        let mut completed = std::collections::BTreeSet::new();
        completed.insert("stage_0".to_string());
        for k in 1..=27 {
            let prev = k - 1;
            if k < 27 {
                completed.insert(format!("stage_{k}"));
            }
            // Two eligible Tier-0 triggers (`npc = "Guide"`) on the exact same storyline at every level!
            scene.push_str(&format!(
                "  @storyline(\"stage_{k}\") {{\n    @trigger(map = \"Town\", npc = \"Guide\", after = \"stage_{prev}\")\n    @trigger(map = \"Town\", npc = \"Guide\", after = \"stage_{prev}\")\n    @say(\"Guide\") {{ \"Stage {k}\" }}\n  }}\n"
            ));
        }
        scene.push_str("}\n");
        files.insert("data/maps/Town/script.scene".into(), scene.into_bytes());

        let proj = LoadedProject::load_with_files(Arc::new(MemoryFiles::new(files))).unwrap();
        let mut game = RunnerGame::new(
            proj,
            RunnerOptions {
                headless: true,
                ..RunnerOptions::default()
            },
        )
        .unwrap();
        let mut seeded_save = game.snapshot_save();
        seeded_save.completed_storylines = completed;
        assert!(game.import_save(&seeded_save.to_json()));
        game.debug_place(2, 3, Direction::Up);

        let t0 = std::time::Instant::now();
        press_btn(&mut game, GbButton::A);
        let elapsed = t0.elapsed();
        assert_eq!(game.dialogue_text(), Some("Guide: Stage 27"));
        assert!(
            elapsed < std::time::Duration::from_millis(500),
            "28-level branching trigger chain must resolve in O(R) time, took {elapsed:?}"
        );
    }
}

#[test]
fn round45_import_save_during_approach_preserves_sight_flag_and_battle_map_hot_reload_preserves_bgm(
) {
    struct MutableFiles(std::sync::RwLock<HashMap<String, Vec<u8>>>);
    impl dotzuki_runner::ProjectFiles for MutableFiles {
        fn read(&self, path: &str) -> anyhow::Result<Vec<u8>> {
            let norm = path.trim_start_matches("./").trim_start_matches('/');
            self.0
                .read()
                .unwrap()
                .get(norm)
                .cloned()
                .ok_or_else(|| anyhow::anyhow!("missing {norm}"))
        }
        fn list(&self, prefix: &str) -> Vec<String> {
            let norm = prefix
                .trim_start_matches("./")
                .trim_start_matches('/')
                .trim_end_matches('/');
            let map = self.0.read().unwrap();
            let mut out: Vec<String> = map
                .keys()
                .filter(|k| {
                    norm.is_empty()
                        || *k == norm
                        || k.strip_prefix(norm)
                            .is_some_and(|rest| rest.starts_with('/'))
                })
                .cloned()
                .collect();
            out.sort();
            out
        }
    }

    // 1. Importing a save in which `SCOUT_SPOTTED` is ALREADY `true` while the
    //    current session is mid-`Mode::Approach` (whose rollback recorded `prev_flag: None`)
    //    MUST NOT erase `SCOUT_SPOTTED` from the loaded save or retrigger the trainer!
    {
        let mut files = build_wild_test_files();
        files.insert(
            "data/maps/Town/objects.json".into(),
            serde_json::to_vec(&serde_json::json!({
                "npcs": [
                    {
                        "id": 1,
                        "name": "Scout",
                        "x": 1,
                        "y": 3,
                        "facing": "right",
                        "sightRange": 3,
                        "sightFlag": "SCOUT_SPOTTED",
                        "talk": "Scout spotted you!"
                    }
                ],
                "warps": []
            }))
            .unwrap(),
        );
        files.insert(
            "data/maps/Town/script.scene".into(),
            b"game_scene Town {\n}\n".to_vec(),
        );

        let proj = LoadedProject::load_with_files(Arc::new(MemoryFiles::new(files))).unwrap();
        let mut game = RunnerGame::new(
            proj,
            RunnerOptions {
                headless: true,
                ..RunnerOptions::default()
            },
        )
        .unwrap();

        // Build a save where Scout was already defeated (`SCOUT_SPOTTED = true`) and player stands at (3, 3).
        game.debug_place(3, 3, Direction::Left);
        let mut completed_save = game.snapshot_save();
        completed_save.flags.insert("SCOUT_SPOTTED".into(), true);
        let completed_json = completed_save.to_json();

        // Now trigger `Mode::Approach` in the current unflagged session (`prev_flag == None`).
        step_frame(&mut game, 0);
        step_frame(&mut game, 0);
        assert!(
            game.flag("SCOUT_SPOTTED"),
            "approach must have started and provisionally set SCOUT_SPOTTED"
        );

        // Import the save mid-approach: `SCOUT_SPOTTED` MUST remain `true` and Scout MUST NOT re-approach!
        assert!(game.import_save(&completed_json));
        assert!(
            game.flag("SCOUT_SPOTTED"),
            "importing save during Mode::Approach must not roll back the loaded save's sightFlag"
        );
        for _ in 0..40 {
            step_frame(&mut game, 0);
        }
        assert_eq!(
            game.dialogue_text(),
            None,
            "already-completed trainer must not retrigger after save import"
        );
    }

    // 2. Hot-reloading the current map (`reload_current_map`) during an active battle
    //    MUST preserve battle BGM uninterrupted, AND if the map's `"music"` changed
    //    during combat, transition to the updated map track when combat ends!
    {
        let mut files = build_wild_test_files();
        let mut manifest: serde_json::Value =
            serde_json::from_slice(&files[".dotzuki-editor.json"]).unwrap();
        manifest["battle"]["music"] = serde_json::json!("battle_bgm");
        files.insert(
            ".dotzuki-editor.json".into(),
            serde_json::to_vec(&manifest).unwrap(),
        );
        for (id, pitch) in [("town_bgm", 1), ("field_bgm", 4), ("battle_bgm", 7)] {
            files.insert(
                format!("data/audio/music/{id}.json"),
                chip_track(id, "music", pitch, true),
            );
        }
        files.insert(
            "data/maps/Town/objects.json".into(),
            serde_json::to_vec(&serde_json::json!({
                "music": "town_bgm",
                "npcs": [],
                "warps": []
            }))
            .unwrap(),
        );
        files.insert(
            "data/monsters/weak.json".into(),
            serde_json::to_vec(&serde_json::json!({
                "id": "weak",
                "name": "Slime",
                "hp": 1,
                "atk": 1,
                "def": 1,
                "spd": 1,
                "skills": ["slash"]
            }))
            .unwrap(),
        );
        files.insert(
            "data/maps/Town/script.scene".into(),
            b"game_scene Town {\n  @storyline(\"fight\") {\n    @trigger(map = \"Town\", coord = [3, 3])\n    res = startWildBattle(\"weak\", 1)\n  }\n}\n"
                .to_vec(),
        );

        let shared = Arc::new(MutableFiles(std::sync::RwLock::new(files)));
        let proj = LoadedProject::load_with_files(shared.clone()).unwrap();
        let mut game = RunnerGame::new(
            proj,
            RunnerOptions {
                headless: true,
                pcm_audio: true,
                rng_seed: Some(1),
                ..RunnerOptions::default()
            },
        )
        .unwrap();
        assert_eq!(game.audio().current_music_id(), Some("town_bgm"));

        // Enter battle at (3, 3): `battle_bgm` starts and suspends `town_bgm`.
        game.debug_place(2, 3, Direction::Right);
        step_frame(&mut game, GbButton::Right.bit_mask());
        while game.is_player_moving() {
            step_frame(&mut game, 0);
        }
        assert!(game.battle().is_some());
        assert_eq!(game.audio().current_music_id(), Some("battle_bgm"));

        // 2a) Hot-reload map without changing music: `battle_bgm` MUST continue uninterrupted!
        assert!(game.reload_current_map());
        assert_eq!(
            game.audio().current_music_id(),
            Some("battle_bgm"),
            "map hot-reload during battle must not overwrite active battle BGM"
        );

        // 2b) Edit map's `objects.json` `"music"` from `"town_bgm"` -> `"field_bgm"` during combat
        //     and hot-reload: `battle_bgm` MUST keep playing during combat, and `"field_bgm"`
        //     MUST resume when combat concludes!
        shared.0.write().unwrap().insert(
            "data/maps/Town/objects.json".into(),
            serde_json::to_vec(&serde_json::json!({
                "music": "field_bgm",
                "npcs": [],
                "warps": []
            }))
            .unwrap(),
        );
        assert!(game.reload_current_map());
        assert_eq!(
            game.audio().current_music_id(),
            Some("battle_bgm"),
            "changing map music during combat hot-reload must keep battle_bgm active until battle ends"
        );

        for _ in 0..80 {
            if game.battle().is_none() {
                break;
            }
            press_btn(&mut game, GbButton::A);
        }
        assert!(game.battle().is_none());
        assert_eq!(
            game.audio().current_music_id(),
            Some("field_bgm"),
            "finishing battle after mid-combat map music edit must transition to the updated map BGM"
        );
    }
}

#[test]
fn round46_whiteout_export_guard_root_records_shared_switchin_cached_save_slots_learnset_parity_and_leader_level(
) {
    // 1. Root-relative data tables (`dataRoot: "."` + table `dir: "."`):
    //    `Records::ids`, `Records::read`, and `invalidate_record_file` resolve
    //    root-level `<id>.json` cleanly without leading `/` or including `.dotzuki-editor.json`.
    {
        let mut root_files: HashMap<String, Vec<u8>> = HashMap::new();
        root_files.insert(
            ".dotzuki-editor.json".into(),
            serde_json::to_vec(&serde_json::json!({
                "name": "RootTableGame",
                "dataRoot": ".",
                "activities": [
                    { "id": "maps", "type": "map", "enabled": true, "config": { "mapsDir": "maps" } },
                    { "id": "data", "type": "data", "enabled": true, "config": {
                        "tables": [
                            { "id": "heroes", "dir": ".", "fields": [] }
                        ]
                    } }
                ],
                "game": { "entryMap": "Town", "titleScreen": false },
                "battle": {
                    "party": { "table": "heroes", "starting": ["aria"] }
                }
            }))
            .unwrap(),
        );
        root_files.insert(
            "aria.json".into(),
            br#"{"id":"aria","name":"RootAria","hp":55,"atk":13,"def":9,"spd":11,"learnset":[{"level":1,"skill":"nonexistent_skill"}]}"#
                .to_vec(),
        );
        let base_wild = build_wild_test_files();
        root_files.insert(
            "maps/Town/map.tmx.json".into(),
            base_wild["data/maps/Town/map.tmx.json"].clone(),
        );
        root_files.insert(
            "maps/Town/tileset.png".into(),
            base_wild["data/maps/Town/tileset.png"].clone(),
        );

        let proj = LoadedProject::load_with_files(Arc::new(MemoryFiles::new(root_files))).unwrap();
        assert!(proj.invalidate_record_file("aria.json"));
        assert!(!proj.invalidate_record_file(".dotzuki-editor.json"));
        let mut game = RunnerGame::new(
            proj,
            RunnerOptions {
                headless: true,
                ..RunnerOptions::default()
            },
        )
        .unwrap();
        // Open Start -> Party: root-level `aria.json` loads AND its unresolved
        // learnset skill `"nonexistent_skill"` is skipped (falling back to `"Skills: Attack"`).
        press_btn(&mut game, GbButton::Start);
        press_btn(&mut game, GbButton::A);
        let party_lines = game.menu_lines().unwrap().join("\n");
        assert!(
            party_lines.contains("RootAria HP 55/55"),
            "root-relative hero record must load cleanly, got:\n{party_lines}"
        );
        assert!(
            party_lines.contains("Skills: Attack") && !party_lines.contains("nonexistent_skill"),
            "unresolved learnset skill must be skipped in Party menu just like BattleSetup, got:\n{party_lines}"
        );
    }

    // 2. Shared RON effect ID across `heldItem` AND an equipped item:
    //    `SwitchIn` hook fires ONCE (via equipped `passive_effects`), and `Residual`
    //    hook fires ONCE (deduplicated across `held_item` + `passive_effects`)!
    {
        let mut files = build_wild_test_files();
        let mut manifest: serde_json::Value =
            serde_json::from_slice(&files[".dotzuki-editor.json"]).unwrap();
        manifest["battle"]["rules"] = serde_json::json!("data/rules.ron");
        manifest["battle"]["items"] = serde_json::json!({
            "table": "items",
            "starting": { "charm_ring": 1 }
        });
        let tables = manifest["activities"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|a| a["type"] == "data")
            .unwrap()["config"]["tables"]
            .as_array_mut()
            .unwrap();
        if !tables.iter().any(|t| t["id"] == "items") {
            tables.push(serde_json::json!({ "id": "items", "dir": "items", "fields": [] }));
        }
        files.insert(
            ".dotzuki-editor.json".into(),
            serde_json::to_vec(&manifest).unwrap(),
        );
        files.insert(
            "data/rules.ron".into(),
            br#"Ruleset(
                stats: ["hp", "atk", "def", "spd"],
                types: [],
                resources: ["mp"],
                type_chart: [],
                effects: [
                    Effect(
                        id: "shared_charm",
                        kind: Item,
                        hooks: [
                            Hook(on: "SwitchIn", do: [
                                Boost(stat: "atk", stages: 1, target: Source),
                            ]),
                            Hook(on: "Residual", do: [
                                HealFraction(num: 1, den: 10, of: MaxHp, target: Target),
                            ]),
                        ],
                    ),
                ],
            )"#
            .to_vec(),
        );
        files.insert(
            "data/heroes/aria.json".into(),
            serde_json::to_vec(&serde_json::json!({
                "id": "aria",
                "name": "Aria",
                "hp": 100,
                "atk": 20,
                "def": 10,
                "spd": 30,
                "heldItem": "shared_charm",
                "skills": ["slash"]
            }))
            .unwrap(),
        );
        files.insert(
            "data/items/charm_ring.json".into(),
            serde_json::to_vec(&serde_json::json!({
                "id": "charm_ring",
                "name": "Charm Ring",
                "slot": "accessory",
                "effect": "shared_charm"
            }))
            .unwrap(),
        );
        files.insert(
            "data/monsters/dummy.json".into(),
            serde_json::to_vec(&serde_json::json!({
                "id": "dummy",
                "name": "Dummy",
                "hp": 500,
                "atk": 1,
                "def": 10,
                "spd": 1,
                "skills": ["slash"]
            }))
            .unwrap(),
        );

        let proj = LoadedProject::load_with_files(Arc::new(MemoryFiles::new(files))).unwrap();
        let setup = dotzuki_runner::battle::BattleSetup::from_project(&proj).unwrap();
        let party_state = vec![dotzuki_runner::battle::PartyMemberState {
            id: "aria".into(),
            hp: 50,
            mp: 10,
            status: None,
            level: 1,
            level_explicit: false,
            exp: 0,
            equipment: HashMap::from([("accessory".into(), "charm_ring".into())]),
        }];
        let mut battle = setup
            .start_with(
                "dummy",
                Box::new(dotzuki_runner::battle::ScriptedRng::new(vec![50, 100, 1])),
                Some(&party_state),
                None,
            )
            .unwrap();
        battle.begin();
        // `SwitchIn` on `"shared_charm"` MUST have fired exactly once (+1 atk stage)!
        assert_eq!(
            battle.player().stages.attack,
            1,
            "equipped item sharing effect ID with heldItem must still fire SwitchIn once"
        );
        // Execute turn 1 so `Residual` runs: 100/10 = +10 HP (50 -> 60 before Dummy's tiny hit),
        // never +20 from duplicate execution!
        for _ in 0..12 {
            if battle.current_line().is_none() {
                break;
            }
            let mut inp = InputState::new();
            inp.set_from_bitmask(GbButton::A.bit_mask());
            battle.update(&inp);
        }
        // Choose Fight -> Slash
        for _ in 0..2 {
            let mut inp = InputState::new();
            inp.set_from_bitmask(GbButton::A.bit_mask());
            battle.update(&inp);
        }
        for _ in 0..20 {
            if battle.current_line().is_none() {
                break;
            }
            let mut inp = InputState::new();
            inp.set_from_bitmask(GbButton::A.bit_mask());
            battle.update(&inp);
        }
        assert!(
            battle.player().hp <= 60,
            "shared Residual hook must heal +10 once (<= 60 HP), got {}",
            battle.player().hp
        );
    }

    // 3. Active party leader level in `GameSave::slot_meta` / `save_slots()` +
    //    cached `MenuView::SaveSlots` metadata across repeated redraws on a mutable VFS!
    {
        struct CountingMutableFiles {
            inner: MemoryFiles,
            tmx_reads: std::sync::atomic::AtomicUsize,
        }
        impl dotzuki_runner::ProjectFiles for CountingMutableFiles {
            fn read(&self, path: &str) -> anyhow::Result<Vec<u8>> {
                if path.ends_with("map.tmx.json") {
                    self.tmx_reads
                        .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                }
                self.inner.read(path)
            }
            fn list(&self, prefix: &str) -> Vec<String> {
                self.inner.list(prefix)
            }
        }

        let mut files = build_wild_test_files();
        files.insert(
            "data/heroes/bryn.json".into(),
            serde_json::to_vec(&serde_json::json!({
                "id": "bryn",
                "name": "Bryn",
                "hp": 70,
                "atk": 15,
                "def": 12,
                "spd": 10,
                "skills": ["slash"]
            }))
            .unwrap(),
        );
        // Add weather so every frame actively redraws the overworld underneath the pause menu.
        files.insert(
            "data/maps/Town/objects.json".into(),
            br#"{"weather":"rain","npcs":[],"warps":[]}"#.to_vec(),
        );
        let save_dir =
            std::env::temp_dir().join(format!("dotzuki-round46-slots-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&save_dir);
        std::fs::create_dir_all(&save_dir).unwrap();
        let save_base = save_dir.join("save.json");

        let counting = Arc::new(CountingMutableFiles {
            inner: MemoryFiles::new(files),
            tmx_reads: std::sync::atomic::AtomicUsize::new(0),
        });
        let proj = LoadedProject::load_with_files(counting.clone()).unwrap();
        let mut game = RunnerGame::new(
            proj,
            RunnerOptions {
                headless: true,
                fresh: true,
                save_file: Some(save_base.clone()),
                write_saves: true,
                ..RunnerOptions::default()
            },
        )
        .unwrap();

        // Import a save where departed `aria` is Lv 10 at index 0 of `party`, while
        // active leader `bryn` (`partyRoster: ["bryn"]`) is Lv 4, and save it to slot 0!
        let mut custom_save = game.snapshot_save();
        custom_save.party = Some(vec![
            dotzuki_runner::save::PartyMemberSave {
                id: "aria".into(),
                hp: 50,
                mp: 10,
                status: None,
                level: 10,
                level_explicit: true,
                exp: 0,
                equipment: HashMap::new(),
            },
            dotzuki_runner::save::PartyMemberSave {
                id: "bryn".into(),
                hp: 70,
                mp: 10,
                status: None,
                level: 4,
                level_explicit: true,
                exp: 0,
                equipment: HashMap::new(),
            },
        ]);
        custom_save.party_roster = Some(vec!["bryn".into()]);
        assert!(game.import_save(&custom_save.to_json()));
        assert!(game.save_to_slot(0));
        let slots = game.save_slots();
        assert_eq!(
            slots[0].lead_level,
            Some(4),
            "slot_meta must report active partyRoster[0] leader's level (4), not departed Aria's (10)"
        );

        // Open Start -> Save (`cursor = 2` -> `A`): entering `MenuView::SaveSlots` validates once,
        // and 10 subsequent `update` + `draw` frames MUST NOT re-read `map.tmx.json`!
        press_btn(&mut game, GbButton::Start);
        press_btn(&mut game, GbButton::Down);
        press_btn(&mut game, GbButton::Down);
        press_btn(&mut game, GbButton::A);
        let menu_rows = game.menu_lines().unwrap();
        assert!(
            menu_rows[0].contains("Lv4"),
            "SaveSlots picker must display active leader Lv4, got: {menu_rows:?}"
        );

        let reads_after_open = counting.tmx_reads.load(std::sync::atomic::Ordering::SeqCst);
        let mut fb = dotzuki_engine::render::FrameBuffer::new(
            dotzuki_engine::render_config::RenderConfig::new(320, 240),
            dotzuki_engine::render::Rgba::BLACK,
        );
        for _ in 0..10 {
            step_frame(&mut game, 0);
            game.draw(&mut fb);
        }
        let reads_after_10_draws = counting.tmx_reads.load(std::sync::atomic::Ordering::SeqCst);
        assert_eq!(
            reads_after_open, reads_after_10_draws,
            "SaveSlots picker must reuse cached slot metadata instead of reloading maps every frame"
        );

        let _ = std::fs::remove_dir_all(&save_dir);
    }

    // 4. Sight-enabled trainer approach MUST NOT walk onto or stop on a linked warp tile
    //    between the NPC and the player (preventing permanent map-exit soft-locks), while
    //    still engaging at distance 1 when the player stands directly adjacent without
    //    traversing the warp!
    {
        let mut files = build_wild_test_files();
        files.insert(
            "data/maps/Town/objects.json".into(),
            serde_json::to_vec(&serde_json::json!({
                "npcs": [
                    {
                        "id": 1,
                        "name": "DoorGuard",
                        "x": 1,
                        "y": 3,
                        "facing": "right",
                        "sightRange": 4,
                        "sightFlag": "GUARD_SEEN",
                        "talk": "Halt!"
                    }
                ],
                "warps": [
                    { "x": 3, "y": 3, "dest_map": "Town", "dest_x": 0, "dest_y": 0 }
                ]
            }))
            .unwrap(),
        );
        files.insert(
            "data/maps/Town/script.scene".into(),
            b"game_scene Town {\n}\n".to_vec(),
        );
        let proj = LoadedProject::load_with_files(Arc::new(MemoryFiles::new(files))).unwrap();
        let mut game = RunnerGame::new(
            proj,
            RunnerOptions {
                headless: true,
                ..RunnerOptions::default()
            },
        )
        .unwrap();

        // Player at (4, 3) with linked warp at (3, 3): approaching 2 tiles Right would
        // park DoorGuard on the warp (3, 3), so LOS must NOT trigger across the warp!
        game.debug_place(4, 3, Direction::Left);
        for _ in 0..45 {
            step_frame(&mut game, 0);
        }
        assert!(
            !game.flag("GUARD_SEEN"),
            "trainer approach must not traverse or park on linked warp (3, 3)"
        );

        // Player at (2, 3) directly in front of DoorGuard (between NPC and warp):
        // distance 1 requires 0 approach steps and engages cleanly without touching (3, 3)!
        game.debug_place(2, 3, Direction::Left);
        for _ in 0..40 {
            step_frame(&mut game, 0);
        }
        assert!(
            game.flag("GUARD_SEEN"),
            "adjacent distance-1 sight encounter must still trigger cleanly"
        );
        assert_eq!(game.dialogue_text(), Some("Halt!"));
    }

    // 3. Round 49: duplicate NPC IDs without explicit `sightFlag` get distinct
    //    default sight flags (while explicit shared `sightFlag`s remain shared),
    //    and legacy saves omitting `"level"` resolve the authored record level
    //    in `save_slots()` previews when `battle.levels` is absent!
    {
        let mut files = build_wild_test_files();
        files.insert(
            "data/heroes/aria.json".into(),
            serde_json::to_vec(&serde_json::json!({
                "id": "aria",
                "name": "Veteran Aria",
                "hp": 100,
                "level": 5,
                "atk": 18,
                "def": 14,
                "spd": 12,
                "skills": ["slash"]
            }))
            .unwrap(),
        );
        files.insert(
            "data/maps/Town/objects.json".into(),
            serde_json::to_vec(&serde_json::json!({
                "npcs": [
                    {
                        "id": 7,
                        "name": "TwinNorth",
                        "x": 1,
                        "y": 1,
                        "facing": "right",
                        "sightRange": 3,
                        "talk": "North patrol!"
                    },
                    {
                        "id": 7,
                        "name": "TwinSouth",
                        "x": 1,
                        "y": 4,
                        "facing": "right",
                        "sightRange": 3,
                        "talk": "South patrol!"
                    }
                ],
                "warps": []
            }))
            .unwrap(),
        );
        files.insert(
            "data/maps/Town/script.scene".into(),
            b"game_scene Town {\n}\n".to_vec(),
        );
        let proj = LoadedProject::load_with_files(Arc::new(MemoryFiles::new(files))).unwrap();
        let mut game = RunnerGame::new(
            proj,
            RunnerOptions {
                headless: true,
                external_saves: true,
                ..RunnerOptions::default()
            },
        )
        .unwrap();

        // Trigger TwinNorth (id=7, index=0) at (2, 1) and dismiss its dialogue.
        game.debug_place(2, 1, Direction::Left);
        for _ in 0..40 {
            step_frame(&mut game, 0);
        }
        assert_eq!(game.dialogue_text(), Some("North patrol!"));
        press_btn(&mut game, GbButton::A);
        assert!(game.dialogue_text().is_none());

        // Step in front of TwinSouth (ALSO id=7, index=1, no explicit `sightFlag`) at (2, 4):
        // TwinNorth's generated sight flag MUST NOT suppress TwinSouth's encounter!
        game.debug_place(2, 4, Direction::Left);
        for _ in 0..40 {
            step_frame(&mut game, 0);
        }
        assert_eq!(
            game.dialogue_text(),
            Some("South patrol!"),
            "duplicate-ID sight NPC without explicit sightFlag must have its own default sight flag"
        );
        press_btn(&mut game, GbButton::A);

        // With `battle.levels` present on `build_wild_test_files()`, a legacy save
        // omitting `"level"` defaults to Lv1 (`effective_saved_level(true) == Some(1)`).
        let legacy_no_roster = serde_json::json!({
            "version": 3,
            "map": "Town",
            "player": { "x": 0, "y": 0, "facing": "down" },
            "party": [{ "id": "aria", "hp": 80, "mp": 0 }]
        });
        assert!(game.boot_external_save(&legacy_no_roster.to_string()));
        assert_eq!(game.save_slots()[0].lead_level, Some(1));

        // Without `battle.levels` in the manifest, a legacy save omitting `"level"`
        // MUST consult the authored record (`"level": 5`), while an explicit `"level": 1`
        // override (`level_explicit == true`) stays `Some(1)`!
        let mut no_levels_files = build_wild_test_files();
        let mut manifest_val: serde_json::Value =
            serde_json::from_slice(&no_levels_files[".dotzuki-editor.json"]).unwrap();
        manifest_val["battle"]
            .as_object_mut()
            .unwrap()
            .remove("levels");
        no_levels_files.insert(
            ".dotzuki-editor.json".into(),
            serde_json::to_vec(&manifest_val).unwrap(),
        );
        no_levels_files.insert(
            "data/heroes/aria.json".into(),
            serde_json::to_vec(&serde_json::json!({
                "id": "aria",
                "name": "Veteran Aria",
                "hp": 100,
                "level": 5,
                "atk": 18,
                "def": 14,
                "spd": 12,
                "skills": ["slash"]
            }))
            .unwrap(),
        );
        let no_levels_proj =
            LoadedProject::load_with_files(Arc::new(MemoryFiles::new(no_levels_files))).unwrap();
        let mut no_levels_game = RunnerGame::new(
            no_levels_proj,
            RunnerOptions {
                headless: true,
                external_saves: true,
                ..RunnerOptions::default()
            },
        )
        .unwrap();

        for legacy_json in [
            legacy_no_roster,
            serde_json::json!({
                "version": 3,
                "map": "Town",
                "player": { "x": 0, "y": 0, "facing": "down" },
                "party": [{ "id": "aria", "hp": 80, "mp": 0 }],
                "partyRoster": ["aria"]
            }),
        ] {
            assert!(no_levels_game.boot_external_save(&legacy_json.to_string()));
            let slots = no_levels_game.save_slots();
            assert_eq!(
                slots[0].lead_level,
                Some(5),
                "legacy save omitting leader `level` on project without `battle.levels` must preview Lv5, got {:?} for {legacy_json}",
                slots[0]
            );
        }
        let explicit_lv1 = serde_json::json!({
            "version": 3,
            "map": "Town",
            "player": { "x": 0, "y": 0, "facing": "down" },
            "party": [{ "id": "aria", "hp": 80, "mp": 0, "level": 1 }]
        });
        assert!(no_levels_game.boot_external_save(&explicit_lv1.to_string()));
        assert_eq!(
            no_levels_game.save_slots()[0].lead_level,
            Some(1),
            "explicit saved level 1 must still preview Lv1"
        );
    }
}
