//! Exercise the public runner with no window, native services or game data.
use dotzuki_engine::{
    device::{Capabilities, Event, Orientation, Request},
    interaction::{Kind, Source},
    viewport::Viewport,
};
use dotzuki_renderer::input::InputState;
use dotzuki_runner::{save::SaveVar, LoadedProject, MemoryFiles, RunnerGame, RunnerOptions};
use std::sync::Arc;

fn boot(script: &str) -> RunnerGame {
    let source = format!("game_scene Main {{ @storylines {{\n{script}\n}} }}");
    let files = MemoryFiles::new(
        [
            (
                ".dotzuki-editor.json",
                r#"{"name":"lab","dataRoot":"./data","game":{"entryScene":"main"}}"#,
            ),
            ("assets/scenes/main.scene", &source),
            (
                "assets/scenes/ui.gui",
                r#"screen Prompt: palette {
  container { region = "controls" height = 72 modal = true layout = "row"
    input = button("{name}") { on_click = "text:name" on_hold = "haptic:20" style = "key" }
    go = button("Go") { on_click = "a" }
  }
}"#,
            ),
            (
                "assets/scenes/ui.style",
                r#"@style key { color = "theme.ink" font = "pixel" }"#,
            ),
            (
                "assets/scenes/ui.theme",
                r##"@theme palette { ink = "#123456" }"##,
            ),
        ]
        .into_iter()
        .map(|(k, v)| (k.into(), v.as_bytes().to_vec()))
        .collect(),
    );
    let project = LoadedProject::load_with_files(Arc::new(files)).unwrap();
    assert!(
        project.report().diagnostics.is_empty(),
        "{:?}",
        project.report().diagnostics
    );
    RunnerGame::new(project, RunnerOptions::default()).unwrap()
}

fn attach(g: &mut RunnerGame) {
    g.host_event(Event::Capabilities {
        value: Capabilities {
            text_input: true,
            haptics: true,
            orientation: true,
            ..Default::default()
        },
    });
    g.host_event(Event::Viewport {
        value: Viewport::single(400., 320.),
    });
}

fn sample(g: &mut RunnerGame, phase: &str, x: u32, ms: u64) -> bool {
    g.host_event(
        serde_json::from_value(serde_json::json!({
            "type":"pointer","source":"touch","phase":phase,"x":x,"y":32,"ms":ms,"id":5
        }))
        .unwrap(),
    )
}

#[test]
fn modal_takes_priority_and_detaches_without_leaking_contacts() {
    let mut g = boot("showScene(\"Prompt\")\n@speaker(\"A\") { \"Hello\" }\nhideScene(\"Prompt\")");
    assert_eq!(g.responsive_screens(), ["Prompt"]);
    assert_eq!(g.mounted_ui_names(), ["Prompt"]);
    assert!(g.overlay(0).is_none());
    attach(&mut g);
    g.enable_touch_panel();
    let (rev, list) = g.overlay(0).unwrap();
    assert_eq!(list.widgets[1].color, "#123456");
    assert!(g.overlay(rev).is_none());
    let panel: serde_json::Value = serde_json::from_str(g.touch_panel(0).unwrap()).unwrap();
    assert!(!g.panel_action(panel["revision"].as_u64().unwrap() as u32, -1));
    assert!(!g.tap(30., 230.));
    // The modal also blocks explicit press edges with no host buttons down.
    g.update(&InputState::from_explicit_channels(0, 0, 1));
    assert!(g.dialogue_text().is_some());
    g.host_event(Event::Buttons {
        source: Source::Keyboard,
        id: 3,
        mask: 1,
    });
    g.update(&InputState::new());
    assert!(g.dialogue_text().is_some());
    assert!(sample(&mut g, "down", 50, 4));
    g.host_event(Event::Viewport {
        value: Viewport::single(420., 320.),
    });
    sample(&mut g, "up", 50, 19);
    assert_eq!(g.next_gesture().unwrap().kind, Kind::Cancel);
    assert!(g.next_request().is_none());
    sample(&mut g, "down", 50, 32);
    g.host_event(Event::Clock { ms: 903 });
    sample(&mut g, "up", 50, 915);
    assert_eq!(g.next_request(), Some(Request::Haptic { ms: 20 }));
    assert!(g.next_request().is_none());
    sample(&mut g, "down", 50, 1000);
    sample(&mut g, "up", 50, 1020);
    assert!(matches!(g.next_request(), Some(Request::TextInput { .. })));
    let t = g.frame_count();
    g.update(&InputState::new());
    assert_eq!(t, g.frame_count());
    g.host_event(Event::Text {
        value: Some("你好".into()),
    });
    assert_eq!(g.overlay(rev).unwrap().1.widgets[1].text, "你好");
    let texture = g.render_overlay().unwrap();
    assert_eq!(texture.data.len(), 420 * 320 * 4);
    assert!(texture.data.as_chunks::<4>().0.iter().any(|p| p[3] != 0));
    sample(&mut g, "down", 301, 1200);
    sample(&mut g, "up", 301, 1220);
    g.update(&InputState::new());
    assert!(g.mounted_ui_names().is_empty());
    assert!(g.overlay(rev).unwrap().1.widgets.is_empty());
    g.host_event(Event::Detach);
    assert!(g.overlay(0).is_none());
    assert!(!g.request_device("orientation:auto"));
}

#[test]
fn services_suspend_boot_scene_until_commit_or_fallback() {
    let script = "@command(\"device\", \"text:name\")\n@speaker(\"B\") { \"Done\" }";
    let mut bare = boot(script);
    bare.update(&InputState::new());
    assert!(bare.dialogue_text().is_some());
    assert!(!bare.device().editing());
    let mut g = boot(script);
    attach(&mut g);
    g.update(&InputState::new());
    assert!(g.device().editing());
    assert!(g.dialogue_text().is_none());
    g.host_event(Event::Text {
        value: Some("Ab".into()),
    });
    g.update(&InputState::new());
    assert_eq!(g.var("name"), Some(&SaveVar::Text("Ab".into())));
    assert!(g.dialogue_text().is_some());
    assert!(g.request_device("text:name"));
    g.host_event(Event::Focus { active: false });
    assert!(!g.host_event(Event::Text {
        value: Some("stale".into())
    }));
    assert!(g.next_request().is_none());
    g.host_event(Event::Focus { active: true });
    assert!(g.request_device("orientation:portrait"));
    assert_eq!(
        g.next_request(),
        Some(Request::Orientation {
            value: Orientation::Portrait
        })
    );
}

#[test]
fn keyboard_and_controller_share_one_edge_and_disconnect_independently() {
    let mut g = boot(
        "@speaker(\"A\") { \"one\" }\n@speaker(\"A\") { \"two\" }\n@speaker(\"A\") { \"three\" }",
    );
    let send = |g: &mut RunnerGame, source, mask| {
        g.host_event(Event::Buttons {
            source,
            id: 7,
            mask,
        })
    };
    send(&mut g, Source::Keyboard, 1);
    send(&mut g, Source::Gamepad, 1);
    g.update(&InputState::new());
    assert_eq!(g.dialogue_text(), Some("A: two"));
    send(&mut g, Source::Keyboard, 0);
    g.update(&InputState::new());
    assert_eq!(g.dialogue_text(), Some("A: two"));
    send(&mut g, Source::Gamepad, 0);
    send(&mut g, Source::Keyboard, 1);
    send(&mut g, Source::Keyboard, 0);
    g.update(&InputState::new());
    assert_eq!(g.dialogue_text(), Some("A: three"));
}
