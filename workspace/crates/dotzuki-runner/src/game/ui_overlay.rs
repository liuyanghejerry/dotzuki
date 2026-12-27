//! Mounted `.gui` screen overlays (`showScene` / `hideScene` / `updateUI`)
//! rendered via `dotzuki-renderer`'s layout engine.

use dotzuki_engine::render::{FrameBuffer, Rgba};
use dotzuki_renderer::layout_engine::registry::ElementRegistry;
use dotzuki_renderer::layout_engine::renderer::render_layout_no_clear as render_screen;
use dotzuki_renderer::layout_engine::types::{
    DataContext, DataValue, FontRegistry, ImageData, ImageRegistry, RenderContext, ScreenLayout,
    TilesetRegistry,
};
use dotzuki_ui::FrameBufferPainter;

use super::RunnerGame;
use crate::save::{MountedUiSave, SaveVar};

/// One currently mounted `.gui` overlay screen.
pub(crate) struct MountedUiScreen {
    pub name: String,
    pub inline_layout_json: Option<String>,
    pub layout: ScreenLayout,
    pub box_bg: Rgba,
    pub responsive: dotzuki_renderer::responsive::Document,
    pub data: serde_json::Map<String, serde_json::Value>,
}

fn json_to_data_value(v: &serde_json::Value) -> DataValue {
    match v {
        serde_json::Value::String(s) => DataValue::Str(s.clone()),
        serde_json::Value::Bool(b) => DataValue::Bool(*b),
        serde_json::Value::Number(n) => n
            .as_i64()
            .map(DataValue::Int)
            .unwrap_or_else(|| DataValue::Float(n.as_f64().unwrap_or(0.0))),
        serde_json::Value::Array(a) => DataValue::List(a.iter().map(json_to_data_value).collect()),
        serde_json::Value::Object(_) => DataValue::Str(v.to_string()),
        serde_json::Value::Null => DataValue::Str(String::new()),
    }
}

impl RunnerGame {
    /// Names of currently mounted `.gui` overlay screens (bottom to top).
    pub fn mounted_ui_names(&self) -> Vec<&str> {
        self.mounted_ui.iter().map(|s| s.name.as_str()).collect()
    }

    /// Mount (or replace) a compiled `.gui` layout by name, or from an inline
    /// layout JSON string when `layout_json` is `Some`.
    pub(crate) fn show_ui_screen(&mut self, scene_name: &str, layout_json: Option<&str>) {
        let inline_layout_json = layout_json
            .filter(|j| !j.trim().is_empty())
            .map(str::to_string);
        let (resolved_json, layout, box_bg) = match inline_layout_json.as_deref() {
            Some(raw) => match self.project.system_ui().parse_inline_layout(raw) {
                Some(parsed) => parsed,
                None => {
                    log::warn!("showScene('{scene_name}'): inline layout parse failed");
                    return;
                }
            },
            None => match self.project.system_ui().layout(scene_name) {
                Some(cached) => (
                    cached.resolved_json.clone(),
                    cached.layout.clone(),
                    cached.box_bg,
                ),
                None => {
                    log::warn!("showScene('{scene_name}'): no compiled .gui layout with that name");
                    return;
                }
            },
        };
        let responsive = match serde_json::from_str(&resolved_json) {
            Ok(doc) => doc,
            Err(e) => {
                log::warn!("showScene('{scene_name}'): invalid responsive layout: {e}");
                return;
            }
        };
        self.mounted_ui.retain(|s| s.name != scene_name);
        self.mounted_ui.push(MountedUiScreen {
            name: scene_name.to_string(),
            inline_layout_json,
            layout,
            box_bg,
            responsive,
            data: serde_json::Map::new(),
        });
        self.retained.invalidate();
        self.invalidate_overlay();
    }

    /// Refresh currently mounted `.gui` screens after a DSL hot-reload so
    /// theme and layout edits apply without remounting.
    pub(crate) fn refresh_mounted_ui_layouts(&mut self) {
        if self.mounted_ui.is_empty() {
            return;
        }
        let sys = self.project.system_ui();
        for screen in &mut self.mounted_ui {
            if let Some(raw) = screen.inline_layout_json.as_deref() {
                if let Some((resolved_json, layout, box_bg)) = sys.parse_inline_layout(raw) {
                    if let Ok(responsive) = serde_json::from_str(&resolved_json) {
                        screen.layout = layout;
                        screen.box_bg = box_bg;
                        screen.responsive = responsive;
                    }
                }
            } else if let Some(cached) = sys.layout(&screen.name) {
                if let Ok(responsive) = serde_json::from_str(&cached.resolved_json) {
                    screen.layout = cached.layout.clone();
                    screen.box_bg = cached.box_bg;
                    screen.responsive = responsive;
                }
            }
        }
    }

    /// Snapshot currently mounted `.gui` screens for save serialization.
    pub(crate) fn export_mounted_ui(&self) -> Vec<MountedUiSave> {
        self.mounted_ui
            .iter()
            .map(|s| MountedUiSave {
                name: s.name.clone(),
                layout_json: s.inline_layout_json.clone(),
                data: s.data.clone(),
            })
            .collect()
    }

    /// Restore persisted `.gui` overlay screens from a save snapshot.
    pub(crate) fn restore_mounted_ui(&mut self, saved: &[MountedUiSave]) {
        self.mounted_ui.clear();
        for entry in saved {
            self.show_ui_screen(&entry.name, entry.layout_json.as_deref());
            if !entry.data.is_empty() {
                if let Some(screen) = self.mounted_ui.iter_mut().find(|s| s.name == entry.name) {
                    screen.data = entry.data.clone();
                }
            }
        }
        self.retained.invalidate();
        self.invalidate_overlay();
    }

    /// Unmount the named `.gui` screen (or all mounted screens when `scene_name`
    /// is empty).
    pub(crate) fn hide_ui_screen(&mut self, scene_name: &str) {
        if scene_name.is_empty() {
            if !self.mounted_ui.is_empty() {
                self.mounted_ui.clear();
                self.retained.invalidate();
                self.invalidate_overlay();
            }
            return;
        }
        let before = self.mounted_ui.len();
        self.mounted_ui.retain(|s| s.name != scene_name);
        if self.mounted_ui.len() != before {
            self.retained.invalidate();
            self.invalidate_overlay();
        }
    }

    /// Merge JSON object bindings from `data_json` into the mounted screen
    /// `scene_name` (or the topmost screen when `scene_name` is empty).
    pub(crate) fn update_ui_screen(&mut self, scene_name: &str, data_json: &str) {
        let target = if scene_name.is_empty() {
            self.mounted_ui.last_mut()
        } else {
            self.mounted_ui.iter_mut().find(|s| s.name == scene_name)
        };
        let Some(screen) = target else {
            log::warn!("updateUI('{scene_name}'): no mounted screen with that name");
            return;
        };
        let parsed = match serde_json::from_str::<serde_json::Value>(data_json) {
            Ok(serde_json::Value::Object(map)) => Ok(map),
            Ok(serde_json::Value::String(inner)) => {
                serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(&inner)
            }
            Ok(other) => {
                log::warn!("updateUI('{scene_name}'): expected JSON object, got {other}");
                return;
            }
            Err(e) => Err(e),
        };
        match parsed {
            Ok(map) => {
                for (k, v) in map {
                    screen.data.insert(k, v);
                }
                self.retained.invalidate();
                self.invalidate_overlay();
            }
            Err(e) => {
                log::warn!("updateUI('{scene_name}'): invalid JSON data: {e}");
            }
        }
    }

    pub(super) fn ui_context(
        &self,
        data: &serde_json::Map<String, serde_json::Value>,
    ) -> DataContext {
        let mut ctx = DataContext::new();
        ctx.set("__lang", self.lang.as_str());
        ctx.set("money", DataValue::Int(i64::from(self.money)));
        for (k, v) in self.flags.iter() {
            ctx.set(k, DataValue::Bool(*v));
        }
        for (k, v) in &self.vars {
            match v {
                SaveVar::Number(n) => {
                    if n.fract() == 0.0 {
                        ctx.set(k, DataValue::Int(*n as i64));
                    } else {
                        ctx.set(k, DataValue::Float(*n));
                    }
                }
                SaveVar::Text(s) => ctx.set(k, DataValue::Str(s.clone())),
            }
        }
        for (k, v) in data {
            ctx.set(k, json_to_data_value(v));
        }
        ctx
    }

    /// Lazily build and cache the project's full-colour [`ImageRegistry`] from
    /// all `*.png` assets under `gfxRoot`, registering relative paths (with and
    /// without `.png`), `gfx/`-prefixed paths, and unambiguous filename stems.
    pub(crate) fn ui_image_registry(&self) -> &ImageRegistry {
        self.ui_images.get_or_init(|| {
            let mut reg = ImageRegistry::default();
            let gfx_root = self.project.gfx_root_rel();
            let mut paths = self.project.files().list(&gfx_root);
            paths.sort();
            for path in paths {
                if !path.to_ascii_lowercase().ends_with(".png") {
                    continue;
                }
                let Ok(bytes) = self.project.files().read_bytes(&path) else {
                    continue;
                };
                let Ok(img) = image::load_from_memory(&bytes) else {
                    continue;
                };
                let rgba = img.to_rgba8();
                let (w, h) = rgba.dimensions();
                let pixels: Vec<Rgba> = rgba
                    .pixels()
                    .map(|p| Rgba::new(p.0[0], p.0[1], p.0[2], p.0[3]))
                    .collect();
                let data = ImageData::new(w, h, pixels);

                let rel = path
                    .strip_prefix(&format!("{gfx_root}/"))
                    .unwrap_or(&path)
                    .to_string();
                let rel_no_ext = rel
                    .strip_suffix(".png")
                    .or_else(|| rel.strip_suffix(".PNG"))
                    .unwrap_or(&rel)
                    .to_string();
                let full_no_ext = path
                    .strip_suffix(".png")
                    .or_else(|| path.strip_suffix(".PNG"))
                    .unwrap_or(&path)
                    .to_string();
                let stem = rel_no_ext
                    .rsplit('/')
                    .next()
                    .unwrap_or(&rel_no_ext)
                    .to_string();

                reg.insert(path.clone(), data.clone());
                reg.insert(full_no_ext, data.clone());
                reg.insert(rel, data.clone());
                reg.insert(rel_no_ext, data.clone());
                reg.entry(stem).or_insert(data);
            }
            reg
        })
    }

    /// Render all mounted `.gui` overlays onto `fb`.
    pub(crate) fn draw_mounted_ui(&self, fb: &mut FrameBuffer) {
        if self.mounted_ui.is_empty() {
            return;
        }
        let fonts = FontRegistry::default();
        let tilesets = TilesetRegistry::default();
        let images = self.ui_image_registry();
        let registry = ElementRegistry::new();
        for screen in &self.mounted_ui {
            if screen.layout.elements.is_empty() && !screen.responsive.roots.is_empty() {
                continue;
            }
            let ctx = self.ui_context(&screen.data);
            let render_ctx = RenderContext::new(
                &screen.layout.screen,
                &screen.layout.theme,
                &fonts,
                &tilesets,
            )
            .with_images(images);
            let mut painter = FrameBufferPainter::new(fb).with_box_bg(screen.box_bg);
            if let Err(e) =
                render_screen(&screen.layout, &ctx, &render_ctx, &registry, &mut painter)
            {
                log::warn!("render mounted UI '{}': {e:?}", screen.name);
            }
        }
    }
}
