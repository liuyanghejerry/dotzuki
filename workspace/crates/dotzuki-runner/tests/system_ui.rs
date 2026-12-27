//! Integration tests for global `.theme` token skinning and the 8 standard
//! built-in system `.gui` screen overrides (`Title`, `DialogBox`, `ChoiceBox`,
//! `PauseMenu`, `PartyMenu`, `BagMenu`, `ShopMenu`, `BattleHud`).

use std::collections::HashMap;
use std::sync::Arc;

use dotzuki_engine::render::{FrameBuffer, Rgba};
use dotzuki_engine::render_config::RenderConfig;
use dotzuki_renderer::input::{GbButton, InputState};
use dotzuki_runner::{
    LoadedProject, MemoryFiles, RunnerGame, RunnerOptions, SystemScreenSlot, SCREEN_H, SCREEN_W,
};

fn make_png(w: u32, h: u32, rgba: [u8; 4]) -> Vec<u8> {
    let mut img = image::RgbaImage::new(w, h);
    for y in 0..h {
        for x in 0..w {
            img.put_pixel(x, y, image::Rgba(rgba));
        }
    }
    let mut out = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .unwrap();
    out
}

fn base_project_files(theme_opt: Option<&str>, title_screen: bool) -> HashMap<String, Vec<u8>> {
    let mut files = HashMap::new();
    let theme_field = match theme_opt {
        Some(t) => format!(r#", "theme": "{t}""#),
        None => String::new(),
    };
    let manifest = format!(
        r#"{{
  "name": "ThemeQuest",
  "dataRoot": "./data",
  "gfxRoot": "./gfx",
  "activities": [
    {{ "id": "maps", "type": "map", "enabled": true, "config": {{ "mapsDir": "maps" }} }},
    {{ "id": "ui", "type": "ui", "enabled": true, "config": {{ "guiRoot": "assets/ui" }} }},
    {{ "id": "title-screen", "type": "title-screen", "enabled": true, "config": {{
      "guiRoot": "assets/ui",
      "layoutFile": "title.gui",
      "bgImage": "gfx/title.png",
      "width": 320,
      "height": 240
    }} }},
    {{ "id": "data", "type": "data", "enabled": true, "config": {{ "tables": [
      {{ "id": "heroes", "dir": "heroes", "fields": [] }},
      {{ "id": "enemies", "dir": "enemies", "fields": [] }},
      {{ "id": "skills", "dir": "skills", "fields": [] }},
      {{ "id": "items", "dir": "items", "fields": [] }}
    ] }} }}
  ],
  "game": {{
    "entryMap": "Town",
    "scenesDir": "assets/scenes",
    "titleScreen": {title_screen}{theme_field}
  }},
  "shop": {{ "currency": "G", "startMoney": 250 }},
  "battle": {{
    "party": {{ "table": "heroes", "starting": ["aria"] }},
    "enemies": {{ "table": "enemies" }},
    "skills": {{ "table": "skills" }},
    "items": {{ "table": "items", "healField": "healHp", "starting": {{ "potion": 2 }} }}
  }}
}}"#
    );
    files.insert(".dotzuki-editor.json".into(), manifest.into_bytes());
    files.insert(
        "data/maps/Town/map.tmx.json".into(),
        br#"{"width":4,"height":4,"tilewidth":16,"tileheight":16,"layers":[{"name":"ground","width":4,"height":4,"data":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1]}],"tilesets":[{"firstgid":1,"name":"ts","tilewidth":16,"tileheight":16,"tilecount":1}]}"#.to_vec(),
    );
    files.insert(
        "data/maps/Town/tileset.png".into(),
        make_png(16, 16, [0x20, 0x50, 0x30, 0xFF]),
    );
    files.insert(
        "data/heroes/aria.json".into(),
        br#"{"id":"aria","name":"Aria","hp":50,"attack":14,"defense":8,"speed":12,"skills":["slash"]}"#.to_vec(),
    );
    files.insert(
        "data/enemies/slime.json".into(),
        br#"{"id":"slime","name":"Slime","hp":30,"attack":6,"defense":4,"speed":5,"skills":["slash"]}"#.to_vec(),
    );
    files.insert(
        "data/skills/slash.json".into(),
        br#"{"id":"slash","name":"Slash","type":"damage","power":12,"accuracy":100}"#.to_vec(),
    );
    files.insert(
        "data/items/potion.json".into(),
        br#"{"id":"potion","name":"Potion","healHp":20,"price":30}"#.to_vec(),
    );
    files.insert(
        "assets/scenes/Town.scene".into(),
        br#"game_scene Town {
  @storylines {
    @speaker("Guide") {
      "Welcome traveler!"
    }
    @choice {
      @option("Shop") {
        openShop(["potion"])
      }
      @option("Battle") {
        startBattle("slime")
      }
      @option("Explore") {
      }
    }
  }
}"#
        .to_vec(),
    );
    files
}

fn new_fb() -> FrameBuffer {
    FrameBuffer::new(
        RenderConfig::new(SCREEN_W as u32, SCREEN_H as u32),
        Rgba::BLACK,
    )
}

fn frame_has_color(fb: &FrameBuffer, target: Rgba) -> bool {
    fb.data
        .chunks_exact(4)
        .any(|px| px[0] == target.r && px[1] == target.g && px[2] == target.b && px[3] == target.a)
}

fn press(game: &mut RunnerGame, button: GbButton) {
    let mut input = InputState::new();
    input.set_from_bitmask(button.bit_mask());
    game.update(&input);
    let mut release = InputState::new();
    release.set_from_bitmask(0);
    game.update(&release);
}

#[test]
fn global_theme_skins_builtin_widgets_and_selects_manifest_game_theme() {
    // 1. Unthemed baseline stays on classic palette (`is_custom == false`).
    let classic_files = base_project_files(None, false);
    let classic_proj = LoadedProject::load_with_files(Arc::new(MemoryFiles::new(classic_files)))
        .expect("load classic project");
    assert!(!classic_proj.ui_theme().is_custom);
    let mut classic_game = RunnerGame::new(
        classic_proj,
        RunnerOptions {
            headless: true,
            ..RunnerOptions::default()
        },
    )
    .expect("boot classic game");
    let mut fb_classic = new_fb();
    classic_game.draw(&mut fb_classic);

    // 2. Multi-theme project with `game.theme = "crimson"` picks `crimson` over `ocean`.
    let mut themed_files = base_project_files(Some("crimson"), false);
    themed_files.insert(
        "assets/ui/palettes.theme".into(),
        br##"@theme ocean {
  surface = "#102040"
  border = "#30a0ff"
  text = "#e0f8ff"
  accent = "#40ffd0"
}

@theme crimson {
  surface = "#2b1218"
  border = "#e84a5f"
  text = "#fff0e6"
  accent = "#ffbe3b"
}"##
        .to_vec(),
    );
    let themed_proj = LoadedProject::load_with_files(Arc::new(MemoryFiles::new(themed_files)))
        .expect("load themed project");
    assert!(themed_proj.ui_theme().is_custom);
    assert_eq!(themed_proj.ui_theme().name.as_deref(), Some("crimson"));
    let expected_bg = Rgba::rgb(0x2B, 0x12, 0x18);
    let expected_border = Rgba::rgb(0xE8, 0x4A, 0x5F);
    let expected_cursor = Rgba::rgb(0xFF, 0xBE, 0x3B);

    let mut game = RunnerGame::new(
        themed_proj,
        RunnerOptions {
            headless: true,
            rng_script: Some(vec![10, 5, 1]),
            ..RunnerOptions::default()
        },
    )
    .expect("boot themed game");

    // Dialogue box uses crimson surface + border.
    assert_eq!(game.dialogue_text(), Some("Guide: Welcome traveler!"));
    let mut fb = new_fb();
    game.draw(&mut fb);
    assert_ne!(fb.data, fb_classic.data);
    assert!(
        frame_has_color(&fb, expected_bg),
        "dialogue box interior must use crimson surface"
    );
    assert!(
        frame_has_color(&fb, expected_border),
        "dialogue box border must use crimson border"
    );

    // Advance into Choice menu -> verify themed cursor & incremental draw_retained parity!
    press(&mut game, GbButton::A);
    assert!(game.choice_options().is_some());
    let mut fb_retained = new_fb();
    game.draw_retained(&mut fb_retained);
    assert!(
        frame_has_color(&fb_retained, expected_cursor),
        "choice cursor must use crimson accent"
    );
    press(&mut game, GbButton::Down);
    game.draw_retained(&mut fb_retained);
    let mut fb_full = new_fb();
    game.draw(&mut fb_full);
    assert_eq!(
        fb_retained.data, fb_full.data,
        "draw_retained cursor move must match full draw under custom .theme"
    );

    // Choose option 2 ("Explore" = Down once more + A) -> open Start menu -> Party panel.
    press(&mut game, GbButton::Down);
    press(&mut game, GbButton::A);
    press(&mut game, GbButton::Start);
    assert!(game.menu_lines().is_some());
    press(&mut game, GbButton::A); // Party view
    game.draw(&mut fb);
    assert!(
        frame_has_color(&fb, expected_bg),
        "Party panel interior must use crimson surface"
    );
    assert!(
        frame_has_color(&fb, expected_border),
        "Party panel border must use crimson border"
    );
    assert!(
        frame_has_color(&fb, expected_cursor),
        "Party panel cursor must use crimson accent"
    );
}

#[test]
fn system_gui_screens_override_all_eight_slots_and_resolve_theme_tokens() {
    let mut files = base_project_files(Some("royal"), true);
    // Custom title background PNG (distinctive teal `#117766`) to prove Title.gui overlays transparently.
    let title_bg_col = Rgba::rgb(0x11, 0x77, 0x66);
    files.insert(
        "gfx/title.png".into(),
        make_png(320, 240, [0x11, 0x77, 0x66, 0xFF]),
    );

    files.insert(
        "assets/ui/royal.theme".into(),
        br##"@theme royal {
  surface = "#1a1428"
  border = "#d4af37"
  text = "#f8f4e8"
  accent = "#ff66aa"
  title_badge = "#22ccee"
  dialog_badge = "#33dd55"
  choice_badge = "#ee7722"
  pause_badge = "#9955ff"
  party_badge = "#ff4477"
  bag_badge = "#44bbff"
  shop_badge = "#ffcc22"
  battle_badge = "#55ff99"
}"##
        .to_vec(),
    );

    // 1. Title.gui (with list widget + @theme.title_badge pixel_rect)
    files.insert(
        "assets/ui/title.gui".into(),
        br#"screen Title {
  pixel_rect {
    rect = {tx: 1, ty: 1, tw: 2, th: 2}
    px = 8
    py = 8
    pw = 12
    ph = 12
    color = "@theme.title_badge"
  }
  text("{title}") {
    rect = {tx: 4, ty: 2, tw: 24, th: 2}
  }
  list("{items}") {
    rect = {tx: 12, ty: 16, tw: 18, th: 10}
    selected = "{cursor}"
  }
}"#
        .to_vec(),
    );

    // 2. DialogBox.gui
    files.insert(
        "assets/ui/dialog_box.gui".into(),
        br#"screen DialogBox {
  panel {
    rect = {tx: 0, ty: 24, tw: 40, th: 6}
    pixel_rect {
      rect = {tx: 1, ty: 25, tw: 1, th: 1}
      px = 10
      py = 200
      pw = 10
      ph = 10
      color = "@theme.dialog_badge"
    }
    text("{text}") {
      rect = {tx: 3, ty: 25, tw: 35, th: 4}
      wrap = "word"
    }
  }
}"#
        .to_vec(),
    );

    // 3. ChoiceBox.gui
    files.insert(
        "assets/ui/choice_box.gui".into(),
        br#"screen ChoiceBox {
  panel {
    rect = {tx: 20, ty: 14, tw: 20, th: 10}
    pixel_rect {
      rect = {tx: 21, ty: 15, tw: 1, th: 1}
      px = 170
      py = 122
      pw = 10
      ph = 10
      color = "@theme.choice_badge"
    }
    list("{options}") {
      rect = {tx: 22, ty: 16, tw: 16, th: 7}
      selected = "{cursor}"
    }
  }
}"#
        .to_vec(),
    );

    // 4. PauseMenu.gui
    files.insert(
        "assets/ui/pause_menu.gui".into(),
        br#"screen PauseMenu {
  panel {
    rect = {tx: 26, ty: 1, tw: 13, th: 12}
    pixel_rect {
      rect = {tx: 27, ty: 2, tw: 1, th: 1}
      px = 218
      py = 18
      pw = 10
      ph = 10
      color = "@theme.pause_badge"
    }
    list("{items}") {
      rect = {tx: 28, ty: 3, tw: 10, th: 8}
      selected = "{cursor}"
    }
  }
}"#
        .to_vec(),
    );

    // 5. PartyMenu.gui
    files.insert(
        "assets/ui/party_menu.gui".into(),
        br#"screen PartyMenu {
  panel {
    rect = {tx: 1, ty: 1, tw: 38, th: 26}
    pixel_rect {
      rect = {tx: 2, ty: 2, tw: 1, th: 1}
      px = 18
      py = 18
      pw = 10
      ph = 10
      color = "@theme.party_badge"
    }
    text("{selected_name}") {
      rect = {tx: 4, ty: 2, tw: 20, th: 2}
    }
    list("{items}") {
      rect = {tx: 3, ty: 5, tw: 34, th: 20}
      selected = "{cursor}"
    }
  }
}"#
        .to_vec(),
    );

    // 6. BagMenu.gui
    files.insert(
        "assets/ui/bag_menu.gui".into(),
        br#"screen BagMenu {
  panel {
    rect = {tx: 10, ty: 2, tw: 28, th: 20}
    pixel_rect {
      rect = {tx: 11, ty: 3, tw: 1, th: 1}
      px = 90
      py = 26
      pw = 10
      ph = 10
      color = "@theme.bag_badge"
    }
    list("{items}") {
      rect = {tx: 12, ty: 5, tw: 24, th: 14}
      selected = "{cursor}"
    }
  }
}"#
        .to_vec(),
    );

    // 7. ShopMenu.gui
    files.insert(
        "assets/ui/shop_menu.gui".into(),
        br#"screen ShopMenu {
  panel {
    rect = {tx: 4, ty: 2, tw: 32, th: 22}
    pixel_rect {
      rect = {tx: 5, ty: 3, tw: 1, th: 1}
      px = 42
      py = 26
      pw = 10
      ph = 10
      color = "@theme.shop_badge"
    }
    list("{items}") {
      rect = {tx: 6, ty: 5, tw: 28, th: 14}
      selected = "{cursor}"
    }
  }
}"#
        .to_vec(),
    );

    // 8. BattleHud.gui
    files.insert(
        "assets/ui/battle_hud.gui".into(),
        br#"screen BattleHud {
  panel {
    rect = {tx: 1, ty: 1, tw: 18, th: 5}
    pixel_rect {
      rect = {tx: 2, ty: 2, tw: 1, th: 1}
      px = 16
      py = 16
      pw = 10
      ph = 10
      color = "@theme.battle_badge"
    }
    text("{enemy_name}") {
      rect = {tx: 4, ty: 2, tw: 14, th: 2}
    }
  }
  panel {
    rect = {tx: 0, ty: 24, tw: 40, th: 6}
    text("{message}") {
      rect = {tx: 2, ty: 25, tw: 22, th: 4}
      wrap = "word"
    }
    list("{menu_items}") {
      rect = {tx: 25, ty: 25, tw: 14, th: 4}
      selected = "{cursor}"
      visible = "{in_menu}"
    }
  }
}"#
        .to_vec(),
    );

    let proj = LoadedProject::load_with_files(Arc::new(MemoryFiles::new(files)))
        .expect("load project with all 8 system .gui screens");
    for slot in SystemScreenSlot::ALL {
        assert!(
            proj.system_ui().system_screen(slot).is_some(),
            "slot {slot:?} must resolve from assets/ui/"
        );
    }

    let mut game = RunnerGame::new(
        proj,
        RunnerOptions {
            headless: true,
            fresh: true,
            rng_script: Some(vec![10, 5, 1]),
            ..RunnerOptions::default()
        },
    )
    .expect("boot game on Title screen");

    // 1. Title screen: both `gfx/title.png` backdrop AND `@theme.title_badge` render!
    assert!(game.in_title_screen());
    let mut fb = new_fb();
    game.draw(&mut fb);
    assert!(
        frame_has_color(&fb, title_bg_col),
        "Title.gui must overlay transparently without wiping gfx/title.png"
    );
    assert!(
        frame_has_color(&fb, Rgba::rgb(0x22, 0xCC, 0xEE)),
        "Title.gui must resolve @theme.title_badge"
    );

    // Start New Game -> enters Town -> on_enter fires Dialogue ("Welcome traveler!").
    press(&mut game, GbButton::A);
    assert!(!game.in_title_screen());
    assert_eq!(game.dialogue_text(), Some("Guide: Welcome traveler!"));
    let mut fb_ret = new_fb();
    game.draw_retained(&mut fb_ret);
    game.draw(&mut fb);
    assert_eq!(
        fb_ret.data, fb.data,
        "draw_retained must match draw on DialogBox.gui"
    );
    assert!(
        frame_has_color(&fb, Rgba::rgb(0x33, 0xDD, 0x55)),
        "DialogBox.gui must render @theme.dialog_badge"
    );

    // 3. Advance into ChoiceBox ("Shop" / "Battle" / "Explore").
    press(&mut game, GbButton::A);
    assert!(game.choice_options().is_some());
    game.draw(&mut fb);
    assert!(
        frame_has_color(&fb, Rgba::rgb(0xEE, 0x77, 0x22)),
        "ChoiceBox.gui must render @theme.choice_badge"
    );

    // 7. Pick option 0 ("Shop") -> opens ShopMenu.gui!
    press(&mut game, GbButton::A);
    assert!(game.shop_lines().is_some());
    game.draw(&mut fb);
    assert!(
        frame_has_color(&fb, Rgba::rgb(0xFF, 0xCC, 0x22)),
        "ShopMenu.gui must render @theme.shop_badge"
    );
    // Close shop with B -> back to overworld.
    press(&mut game, GbButton::B);
    assert!(game.shop_lines().is_none());

    // 4, 5, 6. Open PauseMenu -> PartyMenu -> back -> BagMenu -> close.
    press(&mut game, GbButton::Start);
    assert!(game.menu_lines().is_some());
    game.draw(&mut fb);
    assert!(
        frame_has_color(&fb, Rgba::rgb(0x99, 0x55, 0xFF)),
        "PauseMenu.gui must render @theme.pause_badge"
    );

    // Enter Party (row 0)
    press(&mut game, GbButton::A);
    game.draw(&mut fb);
    assert!(
        frame_has_color(&fb, Rgba::rgb(0xFF, 0x44, 0x77)),
        "PartyMenu.gui must render @theme.party_badge"
    );
    press(&mut game, GbButton::B);

    // Enter Bag (Down + A)
    press(&mut game, GbButton::Down);
    press(&mut game, GbButton::A);
    game.draw(&mut fb);
    assert!(
        frame_has_color(&fb, Rgba::rgb(0x44, 0xBB, 0xFF)),
        "BagMenu.gui must render @theme.bag_badge"
    );
    press(&mut game, GbButton::B);
    press(&mut game, GbButton::B);
    assert!(game.menu_lines().is_none());

    // 8. Trigger BattleHud.gui via a battle scene!
    let mut battle_files = base_project_files(Some("royal"), false);
    battle_files.insert(
        "assets/ui/royal.theme".into(),
        br##"@theme royal {
  surface = "#1a1428"
  border = "#d4af37"
  text = "#f8f4e8"
  battle_badge = "#55ff99"
}"##
        .to_vec(),
    );
    battle_files.insert(
        "assets/ui/battle_hud.gui".into(),
        br#"screen BattleHud {
  panel {
    rect = {tx: 1, ty: 1, tw: 18, th: 5}
    pixel_rect {
      rect = {tx: 2, ty: 2, tw: 1, th: 1}
      px = 16
      py = 16
      pw = 10
      ph = 10
      color = "@theme.battle_badge"
    }
  }
}"#
        .to_vec(),
    );
    battle_files.remove("assets/scenes/Town.scene");
    battle_files.insert(
        "assets/scenes/Town.scene".into(),
        br#"game_scene Town {
  @storylines {
    startBattle("slime")
  }
}"#
        .to_vec(),
    );
    let battle_proj =
        LoadedProject::load_with_files(Arc::new(MemoryFiles::new(battle_files))).unwrap();
    let mut battle_game = RunnerGame::new(
        battle_proj,
        RunnerOptions {
            headless: true,
            rng_script: Some(vec![10, 5, 1]),
            ..RunnerOptions::default()
        },
    )
    .unwrap();
    // Advance past entry wipe frames so top-left HUD pixels are uncovered.
    for _ in 0..20 {
        let idle_in = InputState::new();
        battle_game.update(&idle_in);
    }
    assert!(battle_game.battle().is_some());
    battle_game.draw(&mut fb);
    assert!(
        frame_has_color(&fb, Rgba::rgb(0x55, 0xFF, 0x99)),
        "BattleHud.gui must render @theme.battle_badge over battlefield stage"
    );
    // Battlefield sky backdrop (`0x18, 0x18, 0x28`) remains visible outside HUD panels!
    assert!(
        frame_has_color(&fb, Rgba::rgb(0x18, 0x18, 0x28)),
        "BattleHud.gui must preserve battlefield stage underneath"
    );
}

#[test]
fn hot_reload_refreshes_system_gui_and_theme_in_place() {
    let dir = std::env::temp_dir().join(format!(
        "dotzuki-runner-sysui-reload-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    for (rel, bytes) in base_project_files(None, false) {
        let p = dir.join(&rel);
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(&p, bytes).unwrap();
    }
    std::fs::create_dir_all(dir.join("assets/ui")).unwrap();
    std::fs::write(
        dir.join("assets/ui/main.theme"),
        r##"@theme default {
  surface = "#112233"
  badge = "#aa1122"
}"##,
    )
    .unwrap();

    let proj = LoadedProject::load(&dir).expect("load project from disk");
    let mut game = RunnerGame::new(
        proj,
        RunnerOptions {
            headless: true,
            ..RunnerOptions::default()
        },
    )
    .expect("boot game");

    let mut fb = new_fb();
    game.draw(&mut fb);
    assert!(frame_has_color(&fb, Rgba::rgb(0x11, 0x22, 0x33)));
    assert!(!frame_has_color(&fb, Rgba::rgb(0xAA, 0x11, 0x22)));

    // Add a DialogBox.gui AND update the theme token on disk while dialogue is open!
    std::fs::write(
        dir.join("assets/ui/main.theme"),
        r##"@theme default {
  surface = "#224411"
  badge = "#33eecc"
}"##,
    )
    .unwrap();
    std::fs::write(
        dir.join("assets/ui/dialog_box.gui"),
        r#"screen DialogBox {
  panel {
    rect = {tx: 0, ty: 24, tw: 40, th: 6}
    pixel_rect {
      rect = {tx: 1, ty: 25, tw: 1, th: 1}
      px = 12
      py = 200
      pw = 10
      ph = 10
      color = "@theme.badge"
    }
    text("{text}") {
      rect = {tx: 3, ty: 25, tw: 35, th: 4}
    }
  }
}"#,
    )
    .unwrap();

    assert!(game.reload_scenes());
    game.draw(&mut fb);
    assert!(frame_has_color(&fb, Rgba::rgb(0x22, 0x44, 0x11)));
    assert!(frame_has_color(&fb, Rgba::rgb(0x33, 0xEE, 0xCC)));

    let _ = std::fs::remove_dir_all(&dir);
}

fn rect_non_color_pixels(
    fb: &FrameBuffer,
    tx: u32,
    ty: u32,
    tw: u32,
    th: u32,
    bg: Rgba,
) -> Vec<(u32, u32, [u8; 4])> {
    let mut out = Vec::new();
    let x0 = tx * 8;
    let y0 = ty * 8;
    let x1 = ((tx + tw) * 8).min(fb.width);
    let y1 = ((ty + th) * 8).min(fb.height);
    for y in y0..y1 {
        for x in x0..x1 {
            let idx = ((y * fb.width + x) * 4) as usize;
            let px = [
                fb.data[idx],
                fb.data[idx + 1],
                fb.data[idx + 2],
                fb.data[idx + 3],
            ];
            if px != [bg.r, bg.g, bg.b, bg.a] {
                out.push((x, y, px));
            }
        }
    }
    out
}

#[test]
fn system_gui_lists_render_glyphs_party_cursor_aligns_retained_idles_and_inline_scene_theme_skins()
{
    // 1. Inline `@theme` inside `.scene` (with zero `.theme` files!) skins built-in widgets (M10).
    let mut inline_files = base_project_files(None, false);
    inline_files.insert(
        "assets/scenes/Town.scene".into(),
        br##"game_scene Town {
  @theme ember {
    surface = "#3a1020"
    border = "#ffaa33"
    text = "#fff8ee"
  }

  @storylines {
    @speaker("Elder") {
      "Inline theme active!"
    }
  }
}"##
        .to_vec(),
    );
    let inline_proj = LoadedProject::load_with_files(Arc::new(MemoryFiles::new(inline_files)))
        .expect("load project with inline .scene @theme");
    assert!(inline_proj.ui_theme().is_custom);
    assert_eq!(inline_proj.ui_theme().name.as_deref(), Some("ember"));
    let mut inline_game = RunnerGame::new(
        inline_proj,
        RunnerOptions {
            headless: true,
            ..RunnerOptions::default()
        },
    )
    .unwrap();
    let mut fb_inline = new_fb();
    inline_game.draw(&mut fb_inline);
    assert!(
        frame_has_color(&fb_inline, Rgba::rgb(0x3A, 0x10, 0x20)),
        "inline .scene @theme must skin built-in dialogue surface"
    );
    assert!(
        frame_has_color(&fb_inline, Rgba::rgb(0xFF, 0xAA, 0x33)),
        "inline .scene @theme must skin built-in dialogue border"
    );

    // 2. Two-member party + Title.gui / DialogBox.gui / PauseMenu.gui / PartyMenu.gui:
    //    - `list` elements actually draw glyph/cursor pixels inside their rects and update on `Down` (H2)
    //    - `draw_retained` returns `!damage.present` on consecutive idle frames under custom `.gui` (M3)
    //    - `PartyMenu.gui` `{items}` rows align 1:1 with `{cursor}` across 2 party members (M2)
    let mut files = base_project_files(Some("slate"), true);
    // Update manifest starting party to 2 members (`aria` + `bryn`) and seed `bryn.json`.
    let manifest_two_party = String::from_utf8(files[".dotzuki-editor.json"].clone())
        .unwrap()
        .replace(r#""starting": ["aria"]"#, r#""starting": ["aria", "bryn"]"#);
    files.insert(
        ".dotzuki-editor.json".into(),
        manifest_two_party.into_bytes(),
    );
    files.insert(
        "data/heroes/bryn.json".into(),
        br#"{"id":"bryn","name":"Bryn","hp":65,"attack":18,"defense":11,"speed":9,"skills":["slash"]}"#.to_vec(),
    );
    let title_bg = Rgba::rgb(0x08, 0x24, 0x38);
    files.insert(
        "gfx/title.png".into(),
        make_png(320, 240, [title_bg.r, title_bg.g, title_bg.b, 0xFF]),
    );
    let panel_bg = Rgba::rgb(0x14, 0x18, 0x24);
    files.insert(
        "assets/ui/slate.theme".into(),
        br##"@theme slate {
  surface = "#141824"
  border = "#88aacc"
  text = "#f0f4f8"
  accent = "#ffcc44"
}"##
        .to_vec(),
    );
    files.insert(
        "assets/ui/title.gui".into(),
        br#"screen Title {
  list("{items}") {
    rect = {tx: 10, ty: 14, tw: 20, th: 8}
    selected = "{cursor}"
  }
}"#
        .to_vec(),
    );
    files.insert(
        "assets/ui/dialog_box.gui".into(),
        br#"screen DialogBox {
  panel {
    rect = {tx: 0, ty: 24, tw: 40, th: 6}
    text("{text}") {
      rect = {tx: 2, ty: 25, tw: 36, th: 4}
      wrap = "word"
    }
  }
}"#
        .to_vec(),
    );
    files.insert(
        "assets/ui/pause_menu.gui".into(),
        br#"screen PauseMenu {
  panel {
    rect = {tx: 24, ty: 1, tw: 15, th: 12}
    list("{items}") {
      rect = {tx: 26, ty: 3, tw: 12, th: 8}
      selected = "{cursor}"
    }
  }
}"#
        .to_vec(),
    );
    files.insert(
        "assets/ui/party_menu.gui".into(),
        br#"screen PartyMenu {
  panel {
    rect = {tx: 1, ty: 1, tw: 38, th: 26}
    text("{selected_name}") {
      rect = {tx: 3, ty: 2, tw: 18, th: 1}
    }
    list("{items}") {
      rect = {tx: 3, ty: 5, tw: 34, th: 6}
      selected = "{cursor}"
    }
    list("{detail_lines}") {
      rect = {tx: 3, ty: 13, tw: 34, th: 10}
    }
  }
}"#
        .to_vec(),
    );

    let proj = LoadedProject::load_with_files(Arc::new(MemoryFiles::new(files))).unwrap();
    let mut game = RunnerGame::new(
        proj,
        RunnerOptions {
            headless: true,
            fresh: false,
            ..RunnerOptions::default()
        },
    )
    .unwrap();

    // Title.gui list renders actual non-background glyph pixels and updates when cursor moves Down!
    assert!(game.in_title_screen());
    let mut fb0 = new_fb();
    game.draw(&mut fb0);
    let list_pixels_row0 = rect_non_color_pixels(&fb0, 10, 14, 20, 8, title_bg);
    assert!(
        list_pixels_row0.len() > 30,
        "Title.gui list must render menu text & cursor glyphs, got {} pixels",
        list_pixels_row0.len()
    );
    press(&mut game, GbButton::Down); // cursor 0 ("New Game") -> 1 ("Options")
    let mut fb1 = new_fb();
    game.draw(&mut fb1);
    let list_pixels_row1 = rect_non_color_pixels(&fb1, 10, 14, 20, 8, title_bg);
    assert_ne!(
        list_pixels_row0, list_pixels_row1,
        "pressing Down on Title.gui must move rendered list cursor pixels"
    );

    // Move back to "New Game" and confirm -> opens DialogBox.gui; consecutive idle draw_retained must be clean!
    press(&mut game, GbButton::Up);
    press(&mut game, GbButton::A);
    assert_eq!(game.dialogue_text(), Some("Guide: Welcome traveler!"));
    let mut fb_ret = new_fb();
    let dmg_first = game.draw_retained(&mut fb_ret);
    assert!(
        dmg_first.present,
        "initial DialogBox.gui frame must present"
    );
    let dmg_idle = game.draw_retained(&mut fb_ret);
    assert!(
        !dmg_idle.present,
        "idle frame on DialogBox.gui must return DirtyRegion::empty() without full redraw"
    );

    // Dismiss dialogue -> choose "Explore" (Down twice + A) -> open PauseMenu.gui!
    press(&mut game, GbButton::A);
    press(&mut game, GbButton::Down);
    press(&mut game, GbButton::Down);
    press(&mut game, GbButton::A);
    press(&mut game, GbButton::Start);
    assert!(game.menu_lines().is_some());

    let dmg_pause_open = game.draw_retained(&mut fb_ret);
    assert!(dmg_pause_open.present);
    let dmg_pause_idle = game.draw_retained(&mut fb_ret);
    assert!(
        !dmg_pause_idle.present,
        "idle frame on PauseMenu.gui must return DirtyRegion::empty()"
    );
    let pause_list_row0 = rect_non_color_pixels(&fb_ret, 26, 3, 12, 8, panel_bg);
    assert!(
        pause_list_row0.len() > 30,
        "PauseMenu.gui list must render menu items & cursor glyphs"
    );

    // Enter PartyMenu.gui (row 0) -> check Aria (member 0) vs Bryn (member 1) cursor & header!
    press(&mut game, GbButton::A);
    let mut fb_party0 = new_fb();
    game.draw(&mut fb_party0);
    let header_m0 = rect_non_color_pixels(&fb_party0, 3, 2, 18, 1, panel_bg);
    let rows_m0 = rect_non_color_pixels(&fb_party0, 3, 5, 34, 6, panel_bg);
    let details_m0 = rect_non_color_pixels(&fb_party0, 3, 13, 34, 10, panel_bg);
    assert!(!header_m0.is_empty() && rows_m0.len() > 40 && details_m0.len() > 40);

    // Press Down to select member 1 (`Bryn`): `{selected_name}`, `{items}` cursor row, and `{detail_lines}` all update!
    press(&mut game, GbButton::Down);
    let mut fb_party1 = new_fb();
    game.draw(&mut fb_party1);
    let header_m1 = rect_non_color_pixels(&fb_party1, 3, 2, 18, 1, panel_bg);
    let rows_m1 = rect_non_color_pixels(&fb_party1, 3, 5, 34, 6, panel_bg);
    let details_m1 = rect_non_color_pixels(&fb_party1, 3, 13, 34, 10, panel_bg);
    assert_ne!(
        header_m0, header_m1,
        "PartyMenu selected_name must switch from Aria to Bryn"
    );
    assert_ne!(
        rows_m0, rows_m1,
        "PartyMenu 1-row-per-member list cursor must move to row 1 (Bryn)"
    );
    assert_ne!(
        details_m0, details_m1,
        "PartyMenu detail_lines must switch to Bryn's stats"
    );
}
