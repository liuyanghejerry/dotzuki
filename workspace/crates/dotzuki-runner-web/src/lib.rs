//! Browser playtest shell for `dotzuki-runner`: [`WasmRunner`].
//!
//! The editor (or any web page) ships a whole zero-Rust game project either
//! as a `.dzpk` binary pack ([`WasmRunner::from_pack`] — what
//! `dotzuki export --web` produces) or as a JSON object of `path → base64`
//! file contents (the constructor — what the editor's Play activity posts);
//! this crate boots a [`RunnerGame`] over an in-memory file system
//! ([`MemoryFiles`] / [`PackFiles`](dotzuki_runner::pack::PackFiles)) and
//! exposes a frame-driven `tick(input_bitmask) → RGBA bytes` loop suitable
//! for a `<canvas>` `ImageData` blit. Save persistence is the caller's job:
//! [`WasmRunner::export_save`] hands out save JSON (e.g. for `localStorage`)
//! and [`WasmRunner::import_save`] / the boot `save_json` restore it.
//!
//! ## Input bitmask
//!
//! `tick` takes a `u8` of currently-held buttons, one bit per
//! [`GbButton`](dotzuki_renderer::input::GbButton):
//!
//! | bit | button |
//! |-----|--------|
//! | 0   | A      |
//! | 1   | B      |
//! | 2   | Select |
//! | 3   | Start  |
//! | 4   | Right  |
//! | 5   | Left   |
//! | 6   | Up     |
//! | 7   | Down   |
//!
//! A bit set for exactly one `tick` is a "just pressed" edge; the wrapper
//! keeps the previous frame's mask internally.
//!
//! ## Typical JS loop
//!
//! ```js
//! const runner = new WasmRunner(filesJson, localStorage.getItem("save"), "en");
//! const ctx = canvas.getContext("2d");
//! function frame() {
//!     runner.advance(inputBitmask());
//!     runner.present(ctx, false);
//!     const pcm = runner.take_audio(); // stereo f32 @ 44.1 kHz (may be empty)
//!     if (pcm.length) audioQueue.push(pcm);
//!     const save = runner.export_save();
//!     if (save) localStorage.setItem("save", save);
//!     requestAnimationFrame(frame);
//! }
//! requestAnimationFrame(frame);
//! ```

use std::collections::HashMap;
use std::sync::Arc;

use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use dotzuki_engine::render::{DirtyRegion, FrameBuffer, Rgba};
use dotzuki_engine::render_config::RenderConfig;
use dotzuki_renderer::input::InputState;
use dotzuki_runner::pack::PackFiles;
use dotzuki_runner::vfs::{MemoryFiles, ProjectFiles};
use dotzuki_runner::{LoadedProject, RunnerGame, RunnerOptions};
use wasm_bindgen::prelude::*;

/// Game Boy frame rate the runner is tuned for (matches dotzuki-app's window
/// loop); audio PCM is generated at `SAMPLE_RATE / GB_FRAME_RATE` per tick.
const GB_FRAME_RATE: f32 = 59.7275;

/// Audio sample rate of the rendered PCM (matches dotzuki-runner's `SAMPLE_RATE`).
const SAMPLE_RATE: f32 = 44_100.0;

/// Cap on the undrained audio buffer: 1s of stereo f32. A caller that never
/// takes audio must not grow memory without bound.
const MAX_AUDIO_BUF: usize = SAMPLE_RATE as usize * 2;

/// A booted zero-Rust game project, ready to be driven frame by frame.
///
/// The framebuffer is a fixed [`SCREEN_W`]×[`SCREEN_H`] RGBA surface
/// (320×240, from `dotzuki_runner`'s `game.rs` constants); `tick` returns it as
/// a flat `width * height * 4` byte vector.
#[wasm_bindgen]
pub struct WasmRunner {
    game: RunnerGame,
    input: InputState,
    fb: FrameBuffer,
    pending: DirtyRegion,
    patch: Vec<u8>,
    /// Interleaved stereo f32 @ 44.1 kHz produced since the last
    /// [`take_audio`](Self::take_audio) call.
    audio_buf: Vec<f32>,
    /// Fractional-sample accumulator: each tick generates
    /// `SAMPLE_RATE / GB_FRAME_RATE` (≈738.4) audio frames.
    audio_frac: f32,
    /// `Some(true)` if a non-empty boot `save_json` was restored/staged,
    /// `Some(false)` if a non-empty boot `save_json` was rejected, or `None`
    /// when no boot `save_json` was provided.
    boot_save_restored: Option<bool>,
}

#[wasm_bindgen]
impl WasmRunner {
    /// Boot a project shipped as `files_json`: a JSON object mapping
    /// project-relative POSIX paths (`"data/maps/Town/map.tmx.json"`) to
    /// base64-encoded file contents. `save_json`, when given, is a save
    /// previously produced by [`export_save`](Self::export_save) and is
    /// restored after boot (a corrupt save is ignored, same as the runner's
    /// disk behaviour).
    ///
    /// Fails with a human-readable message naming the offending file/step.
    #[wasm_bindgen(constructor)]
    pub fn new(
        files_json: &str,
        save_json: Option<String>,
        language: Option<String>,
    ) -> Result<WasmRunner, JsValue> {
        #[cfg(all(feature = "debug-panic-hook", target_arch = "wasm32"))]
        console_error_panic_hook::set_once();
        let files = decode_files(files_json).map_err(|e| JsValue::from_str(&e))?;
        Self::boot_with_files(
            Arc::new(MemoryFiles::new(files)),
            save_json.as_deref(),
            language.as_deref(),
        )
        .map_err(|e| JsValue::from_str(&e))
    }

    /// Boot a project shipped as a `.dzpk` binary pack (the format
    /// `dotzuki export --web` writes as `game.dzpk`): no base64, no JSON —
    /// the pack's raw bytes are read in place via
    /// [`PackFiles`](dotzuki_runner::pack::PackFiles). `save_json` behaves as
    /// in the constructor.
    ///
    /// Fails with a human-readable message naming the offending file/step.
    #[wasm_bindgen(js_name = fromPack)]
    pub fn from_pack(pack: Vec<u8>, save_json: Option<String>) -> Result<WasmRunner, JsValue> {
        #[cfg(all(feature = "debug-panic-hook", target_arch = "wasm32"))]
        console_error_panic_hook::set_once();
        let files = PackFiles::from_bytes(pack)
            .map_err(|e| JsValue::from_str(&format!("invalid game pack: {e:#}")))?;
        Self::boot_with_files(Arc::new(files), save_json.as_deref(), None)
            .map_err(|e| JsValue::from_str(&e))
    }

    /// Primary click in logical framebuffer pixels; planning occurs on tick.
    pub fn click_to_move(&mut self, x: f32, y: f32) -> bool {
        self.game.click_to_move(x, y)
    }

    /// Opt in to the phone layout before presenting the first frame.
    pub fn set_touch_ui(&mut self, enabled: bool) {
        self.game.set_touch_ui(enabled);
    }

    pub fn touch_layout(&self, input: &[f32]) -> Vec<f32> {
        dotzuki_mobile::adaptive::touch_layout(input).to_vec()
    }

    /// Enable host-rendered touch panels. Older hosts retain framebuffer UI.
    pub fn host_event(&mut self, json: &str) -> bool {
        let Ok(event) = serde_json::from_str(json) else {
            return false;
        };
        let handled = self.game.host_event(event);
        if !self.game.device().audible() {
            self.audio_buf.clear();
        }
        handled
    }

    pub fn next_request(&mut self) -> Option<String> {
        serde_json::to_string(&self.game.next_request()?).ok()
    }

    pub fn next_gesture(&mut self) -> Option<String> {
        serde_json::to_string(&self.game.next_gesture()?).ok()
    }

    pub fn overlay(&self, after: u32) -> Option<String> {
        self.game.overlay_json(after)
    }

    pub fn overlay_rgba(&mut self) -> Option<Vec<u8>> {
        Some(self.game.render_overlay()?.data)
    }

    pub fn preview_rgba(&mut self, name: &str, viewport: &str) -> Option<Vec<u8>> {
        let v = serde_json::from_str(viewport).ok()?;
        Some(self.game.render_preview(name, v)?.data)
    }

    pub fn responsive_screens(&self) -> String {
        serde_json::to_string(&self.game.responsive_screens()).unwrap()
    }

    pub fn preview_ui(&self, name: &str, viewport: &str) -> Option<String> {
        let v = serde_json::from_str(viewport).ok()?;
        serde_json::to_string(&self.game.preview_ui(name, v)?).ok()
    }

    pub fn enable_touch_panel(&mut self) {
        self.game.enable_touch_panel();
    }

    pub fn touch_panel(&self, after: u32) -> Option<String> {
        self.game.touch_panel(after).map(str::to_owned)
    }

    pub fn panel_action(&mut self, revision: u32, action: i32) -> bool {
        self.game.panel_action(revision, action)
    }

    /// Whether a Menu button can open the pause menu on this frame.
    pub fn can_open_menu(&self) -> bool {
        self.game.can_open_menu()
    }

    /// Forward one tap in framebuffer pixels to the visible menu, dialogue, or map.
    pub fn tap(&mut self, x: f32, y: f32) -> bool {
        self.game.tap(x, y)
    }

    /// Tile coordinates of an NPC under a pointer in framebuffer pixels.
    pub fn npc_at_pixel(&self, x: f32, y: f32) -> Option<Vec<i32>> {
        self.game.npc_at_pixel(x, y).map(|(x, y)| vec![x, y])
    }

    /// Walk to a tile on the current map using the normal pathfinder.
    pub fn walk_to_tile(&mut self, x: i32, y: i32) -> bool {
        self.game.walk_to_tile(x, y)
    }

    /// Face and talk to a neighboring NPC.
    pub fn interact_at(&mut self, x: i32, y: i32) -> bool {
        self.game.interact_at(x, y)
    }

    /// Current map for a host displaying location-dependent controls.
    pub fn map_id(&self) -> Option<String> {
        self.game.current_map_id().map(str::to_owned)
    }

    /// Select a loaded project track, or stop music when the id is omitted.
    pub fn set_music(&mut self, id: Option<String>) -> bool {
        let changed = self.game.select_music(id.as_deref());
        if changed {
            self.audio_buf.clear();
        }
        changed
    }

    /// Cancel a route or pending tap on focus loss or when the host takes input ownership.
    pub fn cancel_navigation(&mut self) {
        self.game.cancel_pointer_input();
    }

    /// Advance one frame: feed `input_bitmask` (see crate docs) to the game,
    /// update, draw, and return the 320×240×4 RGBA framebuffer.
    ///
    /// Also renders this frame's audio into the internal PCM buffer; drain it
    /// with [`take_audio`](Self::take_audio).
    pub fn tick(&mut self, input_bitmask: u8) -> Vec<u8> {
        self.advance(input_bitmask);
        self.fb.data.clone()
    }

    /// Advance input, simulation and audio. Changed pixels accumulate until presented.
    pub fn advance(&mut self, input_bitmask: u8) {
        self.input.set_from_bitmask(u16::from(input_bitmask));
        self.game.update(&self.input);
        self.input.begin_frame();
        self.pending = self.pending.union(&self.game.draw_retained(&mut self.fb));

        // Render this video frame's worth of audio (fractional accumulator so
        // long runs don't drift), then cap the backlog.
        self.audio_frac += SAMPLE_RATE / GB_FRAME_RATE;
        let frames = self.audio_frac.floor() as usize;
        self.audio_frac -= frames as f32;
        self.game.append_audio(frames, &mut self.audio_buf);
        if self.audio_buf.len() > MAX_AUDIO_BUF {
            let excess = self.audio_buf.len() - MAX_AUDIO_BUF;
            self.audio_buf.drain(..excess);
        }
    }

    /// Paint accumulated changes to a retained canvas. Request a full refresh
    /// after a canvas resize or context restoration.
    pub fn present(
        &mut self,
        ctx: &web_sys::CanvasRenderingContext2d,
        full: bool,
    ) -> Result<bool, JsValue> {
        let bounds = DirtyRegion::full(self.fb.width, self.fb.height);
        let area = if full { bounds } else { self.pending };
        if !area.present {
            return Ok(false);
        }
        let pixels = if area == bounds {
            &self.fb.data
        } else {
            self.patch
                .resize(area.width as usize * area.height as usize * 4, 0);
            self.fb.copy_region(area, &mut self.patch);
            &self.patch
        };
        let image = web_sys::ImageData::new_with_u8_clamped_array_and_sh(
            wasm_bindgen::Clamped(pixels.as_slice()),
            area.width,
            area.height,
        )?;
        ctx.put_image_data(&image, f64::from(area.x), f64::from(area.y))?;
        self.pending = DirtyRegion::empty();
        Ok(true)
    }

    /// Drain the audio PCM rendered since the last call: interleaved stereo
    /// f32 (LRLR…) at 44.1 kHz, ready for a WebAudio queue. Empty while the
    /// game is silent (no `data/audio/` tracks, or nothing playing yet).
    #[cfg(target_arch = "wasm32")]
    #[wasm_bindgen(js_name = take_audio)]
    pub fn take_audio_js(&mut self) -> js_sys::Float32Array {
        let pcm = js_sys::Float32Array::from(self.audio_buf.as_slice());
        self.audio_buf.clear();
        pcm
    }

    /// Framebuffer width in pixels.
    pub fn width(&self) -> u32 {
        self.fb.width()
    }

    /// Framebuffer height in pixels.
    pub fn height(&self) -> u32 {
        self.fb.height()
    }

    /// Visible dialogue or choice menu as JSON for accessible player controls.
    /// Returns `None` while the player is walking or no story prompt is open.
    pub fn story_prompt(&self) -> Option<String> {
        if let Some(text) = self.game.dialogue_text() {
            return Some(serde_json::json!({ "text": text }).to_string());
        }
        self.game.choice_menu().map(|(options, selected)| {
            serde_json::json!({ "choices": options, "selected": selected }).to_string()
        })
    }

    /// Battle narration, commands and combatants for accessible host controls.
    pub fn battle_prompt(&self) -> Option<String> {
        let battle = self.game.battle()?;
        let player = battle.player();
        let enemy = battle.enemy();
        Some(serde_json::json!({
            "text": battle.current_line(),
            "choices": battle.menu_items(),
            "selected": battle.cursor(),
            "player": { "name": player.name, "hp": player.hp, "maxHp": player.max_hp, "mp": player.mp },
            "enemy": { "name": enemy.name, "hp": enemy.hp, "maxHp": enemy.max_hp },
        }).to_string())
    }

    /// The current state as save JSON for the caller to persist
    /// (`localStorage`); `None` while the game is in a transient state that
    /// cannot round-trip (mid-scene, mid-warp, battle, shop).
    pub fn export_save(&self) -> Option<String> {
        self.game.export_save()
    }

    /// Restore a save produced by [`export_save`](Self::export_save).
    /// Returns `false` — the game keeps its current state — when the JSON is
    /// unparseable, from a newer save version, or names a map that no longer
    /// loads.
    pub fn import_save(&mut self, json: &str) -> bool {
        let ok = self.game.import_save(json);
        if ok {
            self.game.draw_retained(&mut self.fb);
            self.pending = DirtyRegion::full(self.fb.width, self.fb.height);
        }
        ok
    }

    /// Heal every persisted party member to their exact level- and
    /// equipment-adjusted maxima and clear non-volatile status conditions.
    pub fn heal_party(&mut self) {
        self.game.heal_party_to_full();
        self.game.draw_retained(&mut self.fb);
        self.pending = DirtyRegion::full(self.fb.width, self.fb.height);
    }

    /// Switch the active UI/story language in place without discarding live
    /// mid-step, mid-dialogue, or mid-battle runtime state.
    pub fn set_lang(&mut self, lang: &str) {
        self.game.set_lang(lang);
        self.game.draw(&mut self.fb);
        self.pending = DirtyRegion::full(self.fb.width, self.fb.height);
    }
}

impl WasmRunner {
    /// Take ownership of the pending stereo samples from Rust.
    pub fn take_audio(&mut self) -> Vec<f32> {
        std::mem::take(&mut self.audio_buf)
    }

    /// Native/testable boot path (no `JsValue`): every failure is a plain
    /// `String` naming the file or step that failed.
    fn boot_with_files(
        files: Arc<dyn ProjectFiles>,
        save_json: Option<&str>,
        language: Option<&str>,
    ) -> Result<Self, String> {
        let project = LoadedProject::load_with_files(files)
            .map_err(|e| format!("project load failed: {e:#}"))?;
        let opts = RunnerOptions {
            // WASM shell: no hot-reload watching (no disk), never open an
            // audio device — PCM is rendered per tick and drained via
            // `take_audio` instead — and ignore any disk save (`external_saves`):
            // saves arrive via `save_json`/`import_save` and stay staged behind
            // Title Screen `Continue` when `game.titleScreen` is enabled.
            watch: false,
            headless: true,
            pcm_audio: true,
            fresh: false,
            external_saves: true,
            lang: language.unwrap_or("en").to_string(),
            ..RunnerOptions::default()
        };
        let mut game =
            RunnerGame::new(project, opts).map_err(|e| format!("game boot failed: {e:#}"))?;
        let boot_save_restored = save_json
            .filter(|s| !s.trim().is_empty())
            .map(|json| game.boot_external_save(json));
        let (sw, sh) = game.screen_size();
        let fb = FrameBuffer::new(RenderConfig::new(sw, sh), Rgba::BLACK);
        Ok(Self {
            game,
            input: InputState::new(),
            pending: DirtyRegion::full(fb.width, fb.height),
            patch: Vec::new(),
            fb,
            audio_buf: Vec::new(),
            audio_frac: 0.0,
            boot_save_restored,
        })
    }
}

#[wasm_bindgen]
impl WasmRunner {
    /// Whether a non-empty `save_json` passed to the constructor / `from_pack`
    /// restored (or staged on the Title Screen) cleanly (`Some(true)`), failed
    /// validation/map decode (`Some(false)`), or was omitted (`None`).
    pub fn boot_save_restored(&self) -> Option<bool> {
        self.boot_save_restored
    }
}

/// Decode the `{ path: base64 }` files object into a `MemoryFiles` map.
fn decode_files(files_json: &str) -> Result<HashMap<String, Vec<u8>>, String> {
    let encoded: HashMap<String, String> = serde_json::from_str(files_json)
        .map_err(|e| format!("files_json is not a JSON object of path→base64 strings: {e}"))?;
    let mut out = HashMap::with_capacity(encoded.len());
    for (path, b64) in encoded {
        let bytes = BASE64
            .decode(&b64)
            .map_err(|e| format!("file '{path}': invalid base64: {e}"))?;
        out.insert(path, bytes);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_files_round_trips() {
        let json = format!(
            r#"{{"a/b.txt": "{}", "c.bin": "{}"}}"#,
            BASE64.encode(b"hello"),
            BASE64.encode([0u8, 1, 2, 255])
        );
        let files = decode_files(&json).unwrap();
        assert_eq!(files["a/b.txt"], b"hello");
        assert_eq!(files["c.bin"], vec![0, 1, 2, 255]);
    }

    #[test]
    fn decode_files_reports_the_bad_file() {
        let err = decode_files(r#"{"data/x.png": "!!! not base64 !!!"}"#).unwrap_err();
        assert!(err.contains("data/x.png"), "{err}");
    }

    #[test]
    fn decode_files_rejects_non_object_json() {
        let err = decode_files(r#"["not", "an", "object"]"#).unwrap_err();
        assert!(err.contains("files_json"), "{err}");
    }

    #[test]
    fn boot_fails_with_named_step() {
        // An empty project: the manifest read fails inside project load.
        let err = WasmRunner::boot_with_files(
            Arc::new(MemoryFiles::new(HashMap::new())),
            None,
            Some("zh"),
        )
        .err()
        .expect("boot should fail");
        assert!(err.contains("project load failed"), "{err}");
        assert!(err.contains(".dotzuki-editor.json"), "{err}");
    }

    #[test]
    fn title_screen_stays_up_and_offers_continue_with_external_save() {
        let mut files = HashMap::new();
        files.insert(
            ".dotzuki-editor.json".to_string(),
            serde_json::to_vec(&serde_json::json!({
                "name": "WebTitleSave",
                "dataRoot": "./data",
                "activities": [
                    { "id": "maps", "type": "map", "enabled": true, "config": { "mapsDir": "maps" } }
                ],
                "game": { "entryMap": "Town", "titleScreen": true }
            }))
            .unwrap(),
        );
        files.insert(
            "data/maps/Town/map.tmx.json".to_string(),
            serde_json::to_vec(&serde_json::json!({
                "width": 4,
                "height": 4,
                "tilewidth": 16,
                "tileheight": 16,
                "layers": [
                    { "name": "ground", "width": 4, "height": 4, "data": vec![1u32; 16], "visible": true, "opacity": 1.0 }
                ],
                "tilesets": [{ "firstgid": 1, "name": "ts", "tilewidth": 16, "tileheight": 16, "tilecount": 1 }]
            }))
            .unwrap(),
        );
        let mut img = image::RgbaImage::new(16, 16);
        for px in img.pixels_mut() {
            *px = image::Rgba([0x40, 0x90, 0x50, 0xFF]);
        }
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        files.insert("data/maps/Town/tileset.png".to_string(), png.into_inner());

        let save_json = serde_json::json!({
            "version": 3,
            "map": "Town",
            "player": { "x": 2, "y": 3, "facing": "up" },
            "flags": { "WEB_SAVED": true }
        })
        .to_string();

        let mut runner =
            WasmRunner::boot_with_files(Arc::new(MemoryFiles::new(files)), Some(&save_json), None)
                .expect("boot wasm runner with external save");

        // Must stay on the Title Screen (export_save is None while on Title)
        // and offer New Game / Continue / Options!
        assert!(runner.game.in_title_screen());
        assert_eq!(
            runner.game.title_lines(),
            Some(vec![
                "New Game".to_string(),
                "Continue".to_string(),
                "Options".to_string()
            ])
        );
        assert!(runner.export_save().is_none());

        // Press A (bit 0 = 1) on the default cursor (`Continue`) -> resumes external save!
        runner.advance(1);
        runner.advance(0);
        assert!(!runner.game.in_title_screen());
        assert_eq!(runner.map_id().as_deref(), Some("Town"));
        assert_eq!(runner.game.player_tile(), (2, 3));
        assert!(runner.game.flag("WEB_SAVED"));
        assert_eq!(runner.boot_save_restored(), Some(true));
    }

    #[test]
    fn boot_save_restored_reports_false_when_saved_map_fails_to_decode() {
        let mut files = HashMap::new();
        files.insert(
            ".dotzuki-editor.json".to_string(),
            serde_json::to_vec(&serde_json::json!({
                "name": "SaveRestoreCheck",
                "dataRoot": "./data",
                "activities": [
                    { "id": "maps", "type": "map", "enabled": true, "config": { "mapsDir": "maps" } }
                ],
                "game": { "entryMap": "Town", "titleScreen": false }
            }))
            .unwrap(),
        );
        let tmx_bytes = serde_json::to_vec(&serde_json::json!({
            "width": 2,
            "height": 2,
            "tilewidth": 16,
            "tileheight": 16,
            "layers": [
                { "name": "ground", "width": 2, "height": 2, "data": [1, 1, 1, 1], "visible": true, "opacity": 1.0 }
            ],
            "tilesets": [{ "firstgid": 1, "name": "ts", "tilewidth": 16, "tileheight": 16, "tilecount": 1 }]
        }))
        .unwrap();
        files.insert("data/maps/Town/map.tmx.json".to_string(), tmx_bytes.clone());
        files.insert("data/maps/BrokenCave/map.tmx.json".to_string(), tmx_bytes);
        let mut img = image::RgbaImage::new(16, 16);
        for px in img.pixels_mut() {
            *px = image::Rgba([0x40, 0x90, 0x50, 0xFF]);
        }
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        files.insert("data/maps/Town/tileset.png".to_string(), png.into_inner());
        // `BrokenCave` has `map.tmx.json` (so file-listing prechecks see it),
        // but its `tileset.png` is corrupt so `load_map("BrokenCave")` fails!
        files.insert(
            "data/maps/BrokenCave/tileset.png".to_string(),
            b"not-a-valid-png".to_vec(),
        );

        let save_json = serde_json::json!({
            "version": 3,
            "map": "BrokenCave",
            "player": { "x": 1, "y": 1, "facing": "down" },
            "flags": { "PRECIOUS": true }
        })
        .to_string();

        let runner =
            WasmRunner::boot_with_files(Arc::new(MemoryFiles::new(files)), Some(&save_json), None)
                .expect("entry map Town boots even when saved BrokenCave fails");
        assert_eq!(
            runner.boot_save_restored(),
            Some(false),
            "failed boot_external_save must surface boot_save_restored() == Some(false)"
        );
    }

    #[test]
    fn heal_party_while_party_menu_open_refreshes_cached_lines_and_retained_framebuffer() {
        let mut files = HashMap::new();
        files.insert(
            ".dotzuki-editor.json".to_string(),
            serde_json::to_vec(&serde_json::json!({
                "name": "WebPartyHeal",
                "dataRoot": "./data",
                "activities": [
                    { "id": "maps", "type": "map", "enabled": true, "config": { "mapsDir": "maps" } },
                    {
                        "id": "data",
                        "type": "data",
                        "enabled": true,
                        "config": {
                            "tables": [
                                { "id": "heroes", "dir": "heroes", "fields": [] }
                            ]
                        }
                    }
                ],
                "game": { "entryMap": "Town", "titleScreen": false },
                "battle": {
                    "party": { "table": "heroes" },
                    "resource": "mp"
                }
            }))
            .unwrap(),
        );
        files.insert(
            "data/heroes/aria.json".to_string(),
            serde_json::to_vec(&serde_json::json!({
                "id": "aria",
                "name": "Aria",
                "hp": 100,
                "mp": 30,
                "atk": 12,
                "def": 10,
                "spd": 10
            }))
            .unwrap(),
        );
        files.insert(
            "data/maps/Town/map.tmx.json".to_string(),
            serde_json::to_vec(&serde_json::json!({
                "width": 2,
                "height": 2,
                "tilewidth": 16,
                "tileheight": 16,
                "layers": [
                    { "name": "ground", "width": 2, "height": 2, "data": [1, 1, 1, 1], "visible": true, "opacity": 1.0 }
                ],
                "tilesets": [{ "firstgid": 1, "name": "ts", "tilewidth": 16, "tileheight": 16, "tilecount": 1 }]
            }))
            .unwrap(),
        );
        let mut img = image::RgbaImage::new(16, 16);
        for px in img.pixels_mut() {
            *px = image::Rgba([0x40, 0x90, 0x50, 0xFF]);
        }
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        files.insert("data/maps/Town/tileset.png".to_string(), png.into_inner());

        let injured_save = serde_json::json!({
            "version": 3,
            "map": "Town",
            "player": { "x": 0, "y": 0, "facing": "down" },
            "party": [
                { "id": "aria", "hp": 12, "mp": 3, "status": "poison" }
            ]
        })
        .to_string();

        let mut runner = WasmRunner::boot_with_files(
            Arc::new(MemoryFiles::new(files)),
            Some(&injured_save),
            None,
        )
        .expect("boot wasm runner");

        // Open Start menu (Start = bit 3 => 1 << 3 = 8), then press A (bit 0 => 1) on `Party`.
        runner.advance(8);
        runner.advance(0);
        runner.advance(1);
        runner.advance(0);

        let before_lines = runner.game.menu_lines().expect("Party view open");
        let before_joined = before_lines.join("\n");
        assert!(
            before_joined.contains("12/100") && before_joined.contains("3/30"),
            "expected injured party values in open Party menu, got:\n{before_joined}"
        );
        let before_fb = runner.fb.data.clone();
        runner.pending = DirtyRegion::empty();

        // Trigger Debug Drawer full heal while `MenuView::Party` stays open!
        runner.heal_party();

        let after_lines = runner.game.menu_lines().expect("Party view still open");
        let after_joined = after_lines.join("\n");
        assert!(
            after_joined.contains("100/100")
                && after_joined.contains("30/30")
                && !after_joined.to_ascii_lowercase().contains("poison"),
            "expected open Party menu cache to reflect full heal immediately, got:\n{after_joined}"
        );
        assert!(
            runner.pending.present,
            "heal_party must mark the WASM canvas dirty region for immediate presentation"
        );
        assert_ne!(
            runner.fb.data, before_fb,
            "heal_party must redraw the retained framebuffer with healed party stats"
        );

        // A subsequent idle `advance(0)` must keep displaying the healed pixels.
        let healed_fb = runner.fb.data.clone();
        runner.advance(0);
        assert_eq!(runner.fb.data, healed_fb);
    }
}
