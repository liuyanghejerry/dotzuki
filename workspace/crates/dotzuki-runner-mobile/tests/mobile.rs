use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use dotzuki_runner::pack::encode_pack;
use dotzuki_runner_mobile::{
    dotzuki_mobile_copy_frame, dotzuki_mobile_create, dotzuki_mobile_destroy,
    dotzuki_mobile_frame_len, dotzuki_mobile_tick, MobileRunner,
};

fn tileset_png() -> Vec<u8> {
    let mut image = image::RgbaImage::new(64, 16);
    let colors = [
        [0xff, 0x00, 0x00, 0xff],
        [0x00, 0xff, 0x00, 0xff],
        [0x00, 0x00, 0xff, 0xff],
        [0xff, 0xff, 0x00, 0xff],
    ];
    for (tile, color) in colors.into_iter().enumerate() {
        for y in 0..16 {
            for x in 0..16 {
                image.put_pixel(tile as u32 * 16 + x, y, image::Rgba(color));
            }
        }
    }
    let mut output = Vec::new();
    image::DynamicImage::ImageRgba8(image)
        .write_to(
            &mut std::io::Cursor::new(&mut output),
            image::ImageFormat::Png,
        )
        .unwrap();
    output
}

fn collect(dir: &Path, root: &Path, output: &mut BTreeMap<String, Vec<u8>>) {
    for entry in fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        if path.is_dir() {
            collect(&path, root, output);
        } else {
            let name = path
                .strip_prefix(root)
                .unwrap()
                .components()
                .map(|part| part.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            output.insert(name, fs::read(path).unwrap());
        }
    }
}

fn fixture_files() -> BTreeMap<String, Vec<u8>> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../dotzuki-runner/tests/fixtures/demo");
    let mut files = BTreeMap::new();
    collect(&root, &root, &mut files);
    for map in ["Town", "Cave"] {
        files.insert(format!("data/maps/{map}/tileset.png"), tileset_png());
    }
    files
}

fn fixture_pack() -> Vec<u8> {
    encode_pack(&fixture_files(), serde_json::json!({"test": true}))
}

#[test]
fn boots_ticks_copies_frame_and_round_trips_save() {
    let runner = MobileRunner::from_pack(fixture_pack(), None).expect("boot fixture");
    assert_eq!((runner.width(), runner.height()), (320, 240));

    let mut frame = vec![0; runner.frame_len()];
    for _ in 0..10 {
        runner.tick(0);
        assert_eq!(runner.copy_frame(&mut frame), Ok(320 * 240 * 4));
    }
    assert!(frame.iter().any(|byte| *byte != 0));

    let mut save = None;
    for frame_number in 0..600 {
        runner.tick(if frame_number % 2 == 0 { 1 } else { 0 });
        if let Some(json) = runner.export_save() {
            save = Some(json);
            break;
        }
    }
    let save = save.expect("game reaches a stable state");
    assert!(runner.import_save(&save));
    assert!(!runner.import_save("not save JSON"));
}

#[test]
fn produces_pcm_for_a_playing_track() {
    const TRACK: &str = r#"{
      "id":"theme","kind":"music","tempo":256,
      "channels":[{"hw":"pulse1","commands":[
        {"type":"note_type","speed":12,"param":197},
        {"type":"octave","value":5},
        {"type":"note","pitch":0,"length":4},
        {"type":"rest","length":4},
        {"type":"sound_ret"}
      ]}]
    }"#;
    const SCENE: &str = "game_scene Town {\n\
    @storyline(\"town_enter\") {\n\
        @trigger(map = \"Town\", on_enter = true)\n\
        @command(\"playMusic\", \"theme\")\n\
    }\n\
}\n";
    let mut files = fixture_files();
    files.insert(
        "data/audio/music/theme.json".into(),
        TRACK.as_bytes().to_vec(),
    );
    files.insert(
        "data/maps/Town/script.scene".into(),
        SCENE.as_bytes().to_vec(),
    );
    let pack = encode_pack(&files, serde_json::json!({"test": true}));
    let runner = MobileRunner::from_pack(pack, None).expect("boot audio fixture");

    for _ in 0..10 {
        runner.tick(0);
    }
    let mut pcm = vec![0.0; 20_000];
    let frames = runner.fill_audio(&mut pcm);
    assert!(frames > 0);
    assert!(pcm[..frames as usize * 2]
        .iter()
        .any(|sample| *sample != 0.0));
}

#[test]
fn c_abi_drives_a_real_pack() {
    let pack = fixture_pack();
    let runner = unsafe { dotzuki_mobile_create(pack.as_ptr(), pack.len(), std::ptr::null(), 0) };
    assert!(!runner.is_null());
    let length = unsafe { dotzuki_mobile_frame_len(runner) };
    let mut frame = vec![0; length];
    assert!(unsafe { dotzuki_mobile_tick(runner, 0) });
    assert_eq!(
        unsafe { dotzuki_mobile_copy_frame(runner, frame.as_mut_ptr(), frame.len()) },
        length
    );
    unsafe { dotzuki_mobile_destroy(runner) };
}

#[test]
fn pointer_ffi_preserves_buttons_and_warp_events() {
    use dotzuki_runner_mobile::{
        dotzuki_mobile_cancel_pointer_input, dotzuki_mobile_pointer_click,
    };
    let pack = fixture_pack();
    let runner = unsafe { dotzuki_mobile_create(pack.as_ptr(), pack.len(), std::ptr::null(), 0) };
    assert!(!runner.is_null());
    assert!(!unsafe { dotzuki_mobile_pointer_click(std::ptr::null_mut(), 0.0, 0.0) });
    assert!(!unsafe { dotzuki_mobile_pointer_click(runner, f32::NAN, 0.0) });
    assert!(!unsafe { dotzuki_mobile_pointer_click(runner, 320.0, 0.0) });
    assert!(!unsafe { dotzuki_mobile_pointer_click(runner, 136.0, 120.0) }); // intro
    let runtime = unsafe { &*runner };
    unsafe {
        assert!(dotzuki_mobile_pointer_click(runner, 160.0, 215.0));
        dotzuki_mobile_cancel_pointer_input(runner);
        dotzuki_mobile_tick(runner, 0);
        assert!(
            runtime.export_save().is_none(),
            "cancel left the intro open"
        );
        assert!(dotzuki_mobile_pointer_click(runner, 160.0, 215.0));
        assert!(!dotzuki_mobile_pointer_click(runner, 160.0, 215.0));
        dotzuki_mobile_tick(runner, 0);
    }
    assert!(runtime.export_save().is_some(), "tap closed the intro");
    assert!(unsafe { dotzuki_mobile_pointer_click(runner, 136.0, 120.0) });
    unsafe {
        dotzuki_mobile_cancel_pointer_input(runner);
    }
    for _ in 0..40 {
        unsafe {
            dotzuki_mobile_tick(runner, 0);
        }
    }
    let save: serde_json::Value = serde_json::from_str(&runtime.export_save().unwrap()).unwrap();
    assert_eq!(save["map"], "Town");
    assert!(unsafe { dotzuki_mobile_pointer_click(runner, 136.0, 120.0) });
    for _ in 0..40 {
        unsafe {
            dotzuki_mobile_tick(runner, 0);
        }
    }
    for _ in 0..20 {
        unsafe {
            dotzuki_mobile_tick(runner, 1);
            dotzuki_mobile_tick(runner, 0);
        }
    }
    let save: serde_json::Value = serde_json::from_str(&runtime.export_save().unwrap()).unwrap();
    assert_eq!(save["map"], "Cave");
    unsafe {
        dotzuki_mobile_destroy(runner);
    }
}

#[test]
fn packed_updates_accumulate_until_copied_and_can_restore_a_lost_surface() {
    use dotzuki_mobile::FrameRect;
    use dotzuki_runner_mobile::dotzuki_mobile_copy_frame_update;
    let pack = fixture_pack();
    let runner = unsafe { dotzuki_mobile_create(pack.as_ptr(), pack.len(), std::ptr::null(), 0) };
    assert!(!runner.is_null());
    let runtime = unsafe { &*runner };
    let width = runtime.width() as usize;
    let mut display = vec![0; runtime.frame_len()];
    let mut reference = display.clone();
    let mut patch = display.clone();
    let mut rect = FrameRect::default();
    for _ in 0..20 {
        runtime.tick(1);
        runtime.tick(0);
    }
    for (i, (input, force)) in [(0, false), (0, false), (8, false), (128, false), (0, true)]
        .into_iter()
        .enumerate()
    {
        runtime.tick(input);
        runtime.tick(0); // The last tick is idle; preserve earlier changes.
        let expected = unsafe {
            dotzuki_mobile_copy_frame_update(runner, &mut rect, std::ptr::null_mut(), 0, force)
        };
        if expected > 1 {
            let mut short = [0xAB];
            assert_eq!(
                unsafe {
                    dotzuki_mobile_copy_frame_update(
                        runner,
                        &mut rect,
                        short.as_mut_ptr(),
                        1,
                        force,
                    )
                },
                expected
            );
            assert_eq!(short, [0xAB]);
        }
        let size = unsafe {
            dotzuki_mobile_copy_frame_update(
                runner,
                &mut rect,
                patch.as_mut_ptr(),
                patch.len(),
                force,
            )
        };
        assert_eq!(size, expected);
        match i {
            0 | 4 => assert_eq!(size, display.len()),
            1 => assert_eq!(size, 0),
            2 | 3 => assert!(size > 0 && size < display.len()),
            _ => unreachable!(),
        }
        if size > 0 {
            let stride = rect.width as usize * 4;
            for (y, row) in patch[..size].chunks_exact(stride).enumerate() {
                let dest = ((rect.y as usize + y) * width + rect.x as usize) * 4;
                display[dest..dest + stride].copy_from_slice(row);
            }
        }
        runtime.copy_frame(&mut reference).unwrap();
        assert!(display == reference);
    }
    unsafe {
        dotzuki_mobile_destroy(runner);
    }
}

#[test]
fn optional_panel_uses_revision_and_checked_buffers() {
    use dotzuki_runner_mobile::{
        dotzuki_mobile_copy_panel, dotzuki_mobile_panel_action, dotzuki_mobile_touch_layout,
    };
    let runner = MobileRunner::from_pack(fixture_pack(), None).unwrap();
    let mut buffer = vec![111u8; 1];
    let mut output = [0.; 12];
    let input = [0., 0., 780., 780., 0., 1., 1., 0., 390., 780., 0.];
    unsafe {
        let n = dotzuki_mobile_copy_panel(&runner, 0, buffer.as_mut_ptr(), 1);
        assert!(n > 1);
        assert_eq!(buffer, [111]);
        buffer.resize(n, 0);
        assert_eq!(
            dotzuki_mobile_copy_panel(&runner, 0, buffer.as_mut_ptr(), n),
            n
        );
        let value: serde_json::Value = serde_json::from_slice(&buffer).unwrap();
        let rev = value["revision"].as_u64().unwrap() as u32;
        assert_eq!(
            dotzuki_mobile_copy_panel(&runner, rev, std::ptr::null_mut(), 0),
            0
        );
        assert!(!dotzuki_mobile_panel_action(&runner, 0, 0));
        assert!(!dotzuki_mobile_touch_layout(
            input.as_ptr(),
            8,
            output.as_mut_ptr()
        ));
        assert!(dotzuki_mobile_touch_layout(
            input.as_ptr(),
            input.len(),
            output.as_mut_ptr()
        ));
        assert_eq!((output[3], output[5]), (374., 430.));
    }
}

#[test]
fn window_extension_preserves_requests_and_overlay_revisions_across_short_reads() {
    use dotzuki_runner_mobile::{dotzuki_mobile_copy_host, dotzuki_mobile_host_event};
    let mut files = fixture_files();
    files.insert(
        "data/maps/Town/script.scene".to_string(),
        br#"
game_scene Town { @storylines {
  showScene("Overlay")
  @speaker("Test") { "Hello" }
} }
    "#
        .to_vec(),
    );
    files.insert(
        "assets/scenes/overlay.gui".to_string(),
        br#"
screen Overlay {
  button("Click") { region = "controls" height = 50 on_click = "haptic:22" font = "pixel" }
}
    "#
        .to_vec(),
    );
    let pack = encode_pack(&files, serde_json::json!({}));
    let runner = unsafe { dotzuki_mobile_create(pack.as_ptr(), pack.len(), std::ptr::null(), 0) };
    assert!(!runner.is_null());
    let send = |s: &str| unsafe { dotzuki_mobile_host_event(runner, s.as_ptr(), s.len()) };
    let read = |channel, after, out: &mut [u8]| unsafe {
        dotzuki_mobile_copy_host(runner, channel, after, out.as_mut_ptr(), out.len())
    };
    assert!(!send("invalid"));
    assert!(send(r#"{"type":"capabilities","value":{"haptics":true}}"#));
    assert!(send(
        r#"{"type":"viewport","value":{"width":320,"height":480,"density":2,"scene":[0,0,320,240],"controls":[0,240,320,240]}}"#
    ));
    let n = read(1, 0, &mut []);
    assert!(n > 0);
    let mut data = vec![0; n];
    assert_eq!(read(1, 0, &mut data), n);
    let list: serde_json::Value = serde_json::from_slice(&data).unwrap();
    assert_eq!(list["widgets"][0]["text"], "Click");
    assert_eq!(
        read(1, list["revision"].as_u64().unwrap() as u32, &mut []),
        0
    );
    assert_eq!(read(2, 0, &mut []), 640 * 960 * 4);
    assert!(send(
        r#"{"type":"pointer","source":"mouse","phase":"down","id":9,"x":64,"y":250,"ms":100}"#
    ));
    assert!(send(
        r#"{"type":"pointer","source":"mouse","phase":"up","id":9,"x":64,"y":251,"ms":120}"#
    ));
    let n = read(0, 0, &mut []);
    assert!(n > 1);
    assert_eq!(read(0, 0, &mut [0]), n);
    let mut data = vec![0; n];
    assert_eq!(read(0, 0, &mut data), n);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&data).unwrap(),
        serde_json::json!({"type":"haptic","ms":22})
    );
    assert_eq!(read(0, 0, &mut []), 0);
    let mut gesture = vec![0; read(3, 0, &mut [])];
    assert!(read(3, 0, &mut gesture) > 0);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&gesture).unwrap()["kind"],
        "tap"
    );
    assert_eq!(read(3, 0, &mut []), 0);
    unsafe { dotzuki_mobile_destroy(runner) };
}
