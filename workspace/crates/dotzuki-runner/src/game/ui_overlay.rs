//! Mounted `.gui` screen overlays (`showScene` / `hideScene` / `updateUI`)
//! rendered via `dotzuki-renderer`'s layout engine.

use dotzuki_engine::render::FrameBuffer;
use dotzuki_renderer::layout_engine::deserialize::parse_layout;
use dotzuki_renderer::layout_engine::registry::ElementRegistry;
use dotzuki_renderer::layout_engine::renderer::render_layout as render_screen;
use dotzuki_renderer::layout_engine::types::{
    DataContext, DataValue, FontRegistry, RenderContext, ScreenLayout, TilesetRegistry,
};
use dotzuki_ui::FrameBufferPainter;

use super::RunnerGame;
use crate::save::SaveVar;

/// One currently mounted `.gui` overlay screen.
pub(crate) struct MountedUiScreen {
    pub name: String,
    pub layout: ScreenLayout,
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
        let json = match layout_json {
            Some(j) if !j.trim().is_empty() => j,
            _ => match self.project.ui_layout_json(scene_name) {
                Some(j) => j,
                None => {
                    log::warn!("showScene('{scene_name}'): no compiled .gui layout with that name");
                    return;
                }
            },
        };
        let layout = match parse_layout(json) {
            Ok(l) => l,
            Err(e) => {
                log::warn!("showScene('{scene_name}'): layout parse failed: {e:?}");
                return;
            }
        };
        let responsive = match serde_json::from_str(json) {
            Ok(doc) => doc,
            Err(e) => {
                log::warn!("showScene('{scene_name}'): invalid responsive layout: {e}");
                return;
            }
        };
        self.mounted_ui.retain(|s| s.name != scene_name);
        self.mounted_ui.push(MountedUiScreen {
            name: scene_name.to_string(),
            layout,
            responsive,
            data: serde_json::Map::new(),
        });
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

    /// Render all mounted `.gui` overlays onto `fb`.
    pub(crate) fn draw_mounted_ui(&self, fb: &mut FrameBuffer) {
        if self.mounted_ui.is_empty() {
            return;
        }
        let fonts = FontRegistry::default();
        let tilesets = TilesetRegistry::default();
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
            );
            let mut painter = FrameBufferPainter::new(fb);
            if let Err(e) =
                render_screen(&screen.layout, &ctx, &render_ctx, &registry, &mut painter)
            {
                log::warn!("render mounted UI '{}': {e:?}", screen.name);
            }
        }
    }
}
