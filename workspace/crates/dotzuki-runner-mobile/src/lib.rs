//! The zero-Rust project adapter for the shared mobile host.
use dotzuki_engine::render::{FrameBuffer, Rgba};
use dotzuki_engine::render_config::RenderConfig;
use dotzuki_mobile::{MobileGame, MobileRuntime};
pub use dotzuki_mobile::{ABI_VERSION, AUDIO_SAMPLE_RATE};
use dotzuki_renderer::input::InputState;
use dotzuki_runner::{
    LoadedProject, PackFiles, ProjectFiles, RunnerGame, RunnerOptions, SCREEN_H, SCREEN_W,
};
use std::sync::Arc;
pub struct MobileRunner;
impl MobileRunner {
    pub fn from_pack(pack: Vec<u8>, save_json: Option<&str>) -> Result<MobileRuntime, String> {
        let files: Arc<dyn ProjectFiles> =
            Arc::new(PackFiles::from_bytes(pack).map_err(|e| format!("invalid game pack: {e:#}"))?);
        let project = LoadedProject::load_with_files(files)
            .map_err(|e| format!("project load failed: {e:#}"))?;
        let mut game = RunnerGame::new(
            project,
            RunnerOptions {
                #[cfg(target_os = "wasi")]
                lang: std::env::var("LANG").unwrap_or_else(|_| "en".into()),
                watch: false,
                headless: true,
                pcm_audio: true,
                fresh: true,
                write_saves: false,
                external_saves: true,
                ..RunnerOptions::default()
            },
        )
        .map_err(|e| format!("game boot failed: {e:#}"))?;
        game.set_touch_ui(true);
        if let Some(save) = save_json {
            if !game.import_save(save) {
                return Err("invalid game save".into());
            }
        }
        MobileRuntime::new(RunnerAdapter {
            game,
            input: InputState::new(),
            frame: FrameBuffer::new(
                RenderConfig::new(SCREEN_W as u32, SCREEN_H as u32),
                Rgba::BLACK,
            ),
        })
    }
}
struct RunnerAdapter {
    game: RunnerGame,
    input: InputState,
    frame: FrameBuffer,
}
impl MobileGame for RunnerAdapter {
    fn dimensions(&self) -> (u32, u32) {
        (SCREEN_W as u32, SCREEN_H as u32)
    }
    fn host_event(&mut self, event: dotzuki_engine::device::Event) -> bool {
        self.game.host_event(event)
    }
    fn next_request(&mut self) -> Option<dotzuki_engine::device::Request> {
        self.game.next_request()
    }
    fn next_gesture(&mut self) -> Option<dotzuki_engine::interaction::Gesture> {
        self.game.next_gesture()
    }
    fn overlay(&self, after: u32) -> Option<String> {
        self.game.overlay_json(after)
    }
    fn render_overlay(&mut self) -> Option<FrameBuffer> {
        self.game.render_overlay()
    }
    fn pointer_click(&mut self, x: f32, y: f32) -> bool {
        self.game.tap(x, y)
    }
    fn touch_panel(&mut self, after: u32) -> Option<&str> {
        self.game.enable_touch_panel();
        self.game.touch_panel(after)
    }
    fn panel_action(&mut self, revision: u32, action: i32) -> bool {
        self.game.panel_action(revision, action)
    }
    fn cancel_pointer_input(&mut self) {
        self.game.cancel_pointer_input();
    }
    fn tick(&mut self, bits: u8) {
        self.input.set_from_bitmask(u16::from(bits));
        self.game.update(&self.input);
        self.input.begin_frame();
        self.game.draw_retained(&mut self.frame);
    }
    fn copy_rgba(&self, out: &mut [u8]) {
        out.copy_from_slice(&self.frame.data);
    }
    fn retained_frame(&self) -> Option<&FrameBuffer> {
        Some(&self.frame)
    }
    fn render_audio(&mut self, out: &mut [f32]) {
        self.game.render_audio_into(out);
    }
    fn export_save(&self) -> Option<String> {
        self.game.export_save()
    }
    fn import_save(&mut self, json: &str) -> bool {
        self.game.import_save(json)
    }
}
dotzuki_mobile::export_mobile_abi!(MobileRunner::from_pack);

// A Wasm host cannot pass its own buffers through the mobile C ABI. Allocate
// in linear memory, with alignment suitable for pixels, PCM and FrameRect.
#[cfg(target_os = "wasi")]
mod wasm_buffers {
    use std::alloc::{alloc, dealloc, Layout};

    #[no_mangle]
    pub extern "C" fn dotzuki_alloc(bytes: usize) -> *mut u8 {
        let Ok(layout) = Layout::from_size_align(bytes, 8) else {
            return std::ptr::null_mut();
        };
        if bytes == 0 {
            return std::ptr::null_mut();
        }
        // SAFETY: the layout has nonzero size.
        unsafe { alloc(layout) }
    }

    /// # Safety
    /// The pointer must be live and come from `dotzuki_alloc(bytes)`.
    #[no_mangle]
    pub unsafe extern "C" fn dotzuki_free(ptr: *mut u8, bytes: usize) {
        if !ptr.is_null() {
            let layout = Layout::from_size_align(bytes, 8).expect("allocation layout");
            unsafe { dealloc(ptr, layout) };
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ffi_rejects_empty_pack_and_reports_error() {
        let runner = unsafe { dotzuki_mobile_create(std::ptr::null(), 0, std::ptr::null(), 0) };
        assert!(runner.is_null());
        let len = unsafe { dotzuki_mobile_last_error(std::ptr::null_mut(), 0) };
        let mut message = vec![0; len];
        unsafe { dotzuki_mobile_last_error(message.as_mut_ptr(), message.len()) };
        assert!(String::from_utf8_lossy(&message).contains("null or empty"));
    }

    #[test]
    fn abi_is_versioned() {
        assert_eq!(dotzuki_mobile_abi_version(), 1);
    }
}
