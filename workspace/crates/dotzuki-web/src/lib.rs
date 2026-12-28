use wasm_bindgen::prelude::*;

use dotzuki_renderer::layout_engine::deserialize::parse_layout;
use dotzuki_renderer::layout_engine::registry::ElementRegistry;
use dotzuki_renderer::layout_engine::renderer::render_layout as render_screen;
use dotzuki_renderer::layout_engine::theme_tokens::{
    expand_theme_tokens, merge_theme_defaults, parse_compiled_theme_json, pick_token,
    resolve_ui_panel_palette, rgba_to_css_hex, synthesize_layout_theme, ResolvedUiPalette,
    TokenMap,
};
use dotzuki_renderer::layout_engine::types::{
    DataContext, DataValue, FontRegistry, RenderContext, Theme, TilesetRegistry,
};
use dotzuki_renderer::{FrameBuffer, RenderConfig};

/// Real-engine audio playback (`render_audio_pcm`, `audio_sample_rate`).
mod audio;

/// pixels + winit game shell (feature `game-shell`): browser canvas + native
/// fallback window around a [`GameLoop`].
#[cfg(feature = "game-shell")]
pub mod game_shell;

/// BroadcastChannel link transport (feature `link`): serverless tab-to-tab
/// link play over the game's own message type.
#[cfg(feature = "link")]
pub mod link;

#[cfg(feature = "game-shell")]
pub use game_shell::{run_game, GameLoop, GameShellConfig, GameShellError};

use dotzuki_engine::render::Rgba;
use dotzuki_ui::FrameBufferPainter;

/// Log a warning message (goes to stderr; in WASM this reaches the browser
/// console when using `wasm-bindgen` test runner or `console_log`).
fn log_warn(msg: &str) {
    eprintln!("[dotzuki-web] WARN: {}", msg);
}

/// Log an error message.
fn log_error(msg: &str) {
    eprintln!("[dotzuki-web] ERROR: {}", msg);
}

#[cfg(all(feature = "debug-panic-hook", target_arch = "wasm32"))]
#[wasm_bindgen]
pub fn install_panic_hook() {
    console_error_panic_hook::set_once();
}

/// Generic, **game-agnostic** layout preview for editors.
///
/// Compiles raw `.gui` source, renders at an arbitrary `width`×`height`, lets
/// the editor inject the screen `theme` (so high-resolution / proportional /
/// themed layouts preview exactly as in-game) and supplies the data bindings
/// itself as JSON. Game-specific `custom:*` elements are NOT registered here
/// (the engine cannot know them); games that have any ship their own preview
/// WASM built on `dotzuki-renderer`'s layout engine.
///
/// * `source`     — raw `.gui` DSL text.
/// * `width/height` — framebuffer size in pixels (e.g. 426×240 for wuxia).
/// * `theme_json` — a `Theme` object (`{bg_color, text_mode, ink, …}`); empty
///   string keeps the layout's own theme (default GB white/tile).
/// * `data_json`  — an object of template bindings; values may be nested arrays
///   (→ `DataValue::List`) to feed `list`/`flex_list` rows.
/// * `lang`       — 0=en, 1=zh for `@t(...)` text.
///
/// Returns a `width*height*4` RGBA buffer, or empty on compile/parse error.
#[wasm_bindgen]
pub fn render_gui(
    source: &str,
    width: u32,
    height: u32,
    theme_json: &str,
    data_json: &str,
    lang: u32,
) -> Vec<u8> {
    // 1. Compile the `.gui` source → schema-v2 JSON → ScreenLayout.
    //    A declarations-only component prelude (`component Foo { ... }`) is a
    //    valid `.gui` file but has no screen to render — return an empty buffer
    //    silently instead of logging a compile error.
    let json = match parse_gui_doc(source) {
        Ok(dotzuki_engine_dsl::ast::Document::Screen(screen)) => {
            match dotzuki_engine_dsl::codegen::json_ui::compile_screen(&screen) {
                Ok(j) => j,
                Err(e) => {
                    log_error(&format!("render_gui: compile failed: {e}"));
                    return Vec::new();
                }
            }
        }
        Ok(dotzuki_engine_dsl::ast::Document::Components(_)) => return Vec::new(),
        Ok(_) => {
            log_error("render_gui: expected a screen layout (screen { ... })");
            return Vec::new();
        }
        Err(e) => {
            log_error(&format!("render_gui: compile failed: {e}"));
            return Vec::new();
        }
    };
    // 1.5. Expand `@theme.<token>` / `palette_name` from any project `.theme`
    //      sources passed alongside `theme_json`, sharing exact runtime rules.
    let (resolved_json, resolved_palette_theme, explicit_override_theme) =
        resolve_preview_theme(&json, theme_json);

    let mut layout = match parse_layout(&resolved_json) {
        Ok(l) => l,
        Err(e) => {
            log_error(&format!("render_gui: parse failed: {e:?}"));
            return Vec::new();
        }
    };

    // 2. Apply synthesized `@theme` defaults and any explicit editor `Theme`
    //    overrides (such as TitleActivity's transparent `#00000000` bg_color).
    if let Some((lt, has_explicit_text_mode)) = resolved_palette_theme {
        merge_theme_defaults(&mut layout.theme, &lt, false);
        if let Some(ov) = explicit_override_theme {
            if !ov.has_bg_color_ignored {
                layout.theme.bg_color = ov.theme.bg_color;
            }
            if !has_explicit_text_mode && ov.has_text_mode {
                layout.theme.text_mode = ov.theme.text_mode;
            }
            if ov.has_default_font {
                layout.theme.default_font = ov.theme.default_font;
            }
            if ov.theme.ink.is_some() {
                layout.theme.ink = ov.theme.ink;
            }
            if ov.theme.panel_bg.is_some() {
                layout.theme.panel_bg = ov.theme.panel_bg;
            }
            if ov.theme.panel_border.is_some() {
                layout.theme.panel_border = ov.theme.panel_border;
            }
            if ov.theme.cursor_color.is_some() {
                layout.theme.cursor_color = ov.theme.cursor_color;
            }
        }
    } else if let Some(ov) = explicit_override_theme {
        layout.theme = ov.theme;
    }

    // 3. Data context from the editor's mock bindings (recursive: nested arrays
    //    become DataValue::List for flex_list/list rows).
    let mut ctx = DataContext::new();
    ctx.set("__lang", if lang == 1 { "zh" } else { "en" });
    if !data_json.is_empty() {
        match serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(data_json) {
            Ok(map) => {
                for (key, value) in map {
                    ctx.set(&key, json_to_data_value(&value));
                }
            }
            Err(e) => log_warn(&format!("render_gui: data parse failed: {e}")),
        }
    }

    // 4. Render at the requested size (render_layout clears to the theme bg).
    let fonts = FontRegistry::default();
    let tilesets = TilesetRegistry::default();
    let render_ctx = RenderContext::new(&layout.screen, &layout.theme, &fonts, &tilesets);
    let mut fb = FrameBuffer::new(RenderConfig::new(width, height), Rgba::WHITE);
    {
        let mut painter = FrameBufferPainter::new(&mut fb);
        if let Some(bg) = layout.theme.panel_bg_color() {
            painter = painter.with_box_bg(bg);
        }
        let registry = ElementRegistry::new();
        if let Err(e) = render_screen(&layout, &ctx, &render_ctx, &registry, &mut painter) {
            log_error(&format!("render_gui: render failed: {e:?}"));
        }
    }
    fb.data
}

struct ExplicitThemeOverride {
    theme: Theme,
    has_bg_color_ignored: bool,
    has_text_mode: bool,
    has_default_font: bool,
}

fn resolve_preview_theme(
    compiled_screen_json: &str,
    theme_json: &str,
) -> (String, Option<(Theme, bool)>, Option<ExplicitThemeOverride>) {
    if theme_json.trim().is_empty() {
        return (compiled_screen_json.to_string(), None, None);
    }
    let Ok(mut meta) =
        serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(theme_json)
    else {
        log_warn("render_gui: theme parse failed: expected JSON object");
        return (compiled_screen_json.to_string(), None, None);
    };

    let active_theme_hint = meta
        .remove("active_theme")
        .and_then(|v| v.as_str().map(str::to_string));
    let theme_sources = meta.remove("theme_sources");

    let mut ordered_names: Vec<String> = Vec::new();
    let mut palettes: Vec<(String, TokenMap)> = Vec::new();
    if let Some(serde_json::Value::Array(sources)) = theme_sources {
        let files = collect_theme_compile_inputs(&sources);
        if !files.is_empty() {
            let report = dotzuki_engine_dsl::compiler::compile_files(&files, None);
            for (_, t_json, _) in &report.themes {
                for (t_name, t_tokens) in parse_compiled_theme_json(t_json) {
                    if !ordered_names.iter().any(|n| n == &t_name) {
                        ordered_names.push(t_name.clone());
                    }
                    if let Some(existing) = palettes.iter_mut().find(|(n, _)| n == &t_name) {
                        existing.1 = t_tokens;
                    } else {
                        palettes.push((t_name, t_tokens));
                    }
                }
            }
        }
    }

    let explicit_override = if meta.is_empty() {
        None
    } else {
        let has_bg = meta.contains_key("bg_color");
        let has_text_mode = meta.contains_key("text_mode");
        let has_default_font = meta.contains_key("default_font");
        if !has_bg {
            meta.insert(
                "bg_color".to_string(),
                serde_json::Value::String("#FFFFFF".to_string()),
            );
        }
        match serde_json::from_value::<Theme>(serde_json::Value::Object(meta)) {
            Ok(t) => Some(ExplicitThemeOverride {
                theme: t,
                has_bg_color_ignored: !has_bg,
                has_text_mode,
                has_default_font,
            }),
            Err(e) => {
                log_warn(&format!("render_gui: theme parse failed: {e}"));
                None
            }
        }
    };

    if palettes.is_empty() {
        return (compiled_screen_json.to_string(), None, explicit_override);
    }

    let Ok(mut doc) = serde_json::from_str::<serde_json::Value>(compiled_screen_json) else {
        return (compiled_screen_json.to_string(), None, explicit_override);
    };

    let find_palette = |target: &str| -> Option<&TokenMap> {
        palettes
            .iter()
            .find(|(n, _)| n == target)
            .or_else(|| {
                palettes
                    .iter()
                    .find(|(n, _)| n.eq_ignore_ascii_case(target))
            })
            .map(|(_, t)| t)
    };

    let chosen_tokens = doc
        .get("palette_name")
        .and_then(serde_json::Value::as_str)
        .and_then(find_palette)
        .or_else(|| {
            active_theme_hint
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .and_then(find_palette)
        })
        .or_else(|| find_palette("default"))
        .or_else(|| find_palette("main"))
        .or_else(|| palettes.first().map(|(_, t)| t));

    let Some(tokens) = chosen_tokens else {
        return (compiled_screen_json.to_string(), None, explicit_override);
    };

    expand_theme_tokens(&mut doc, tokens);
    let resolved_json =
        serde_json::to_string(&doc).unwrap_or_else(|_| compiled_screen_json.to_string());
    let synth = synthesize_layout_theme(tokens);
    let has_explicit_text_mode = pick_token(tokens, &["text_mode"]).is_some();
    (
        resolved_json,
        Some((synth, has_explicit_text_mode)),
        explicit_override,
    )
}

/// Convert a JSON array of raw `.theme`/`.scene` strings OR `{ path, source }`
/// objects into `(ext, path, content)` tuples for `compile_files`.
/// Uses zero-padded synthetic names (`preview_00000.<ext>`) so lexicographic
/// sort order preserves input array precedence even past 10 sources.
fn collect_theme_compile_inputs(sources: &[serde_json::Value]) -> Vec<(String, String, String)> {
    let mut files = Vec::new();
    for (i, item) in sources.iter().enumerate() {
        let (path_hint, src) = match item {
            serde_json::Value::String(s) => (None, s.as_str()),
            serde_json::Value::Object(map) => {
                let Some(s) = map.get("source").and_then(serde_json::Value::as_str) else {
                    continue;
                };
                let p = map.get("path").and_then(serde_json::Value::as_str);
                (p, s)
            }
            _ => continue,
        };
        let is_scene = match path_hint {
            Some(p) => p.ends_with(".scene"),
            None => src.contains("game_scene "),
        };
        let ext = if is_scene { "scene" } else { "theme" };
        let virtual_path = match path_hint {
            Some(p) if !p.trim().is_empty() => format!("preview_{i:05}_{p}"),
            _ => format!("preview_{i:05}.{ext}"),
        };
        files.push((ext.to_string(), virtual_path, src.to_string()));
    }
    files
}

/// Resolve the exact built-in panel palette for a `.theme` / `.scene` source
/// list using the shared `dotzuki_renderer::layout_engine::theme_tokens` SSOT
/// (identical to `dotzuki-runner`'s `UiTheme::from_tokens`).
///
/// * `theme_sources_json` — JSON array of raw `.theme`/`.scene` strings or
///   `{ "path": "...", "source": "..." }` objects.
/// * `active_theme`       — optional requested `@theme` name (empty = auto).
#[wasm_bindgen]
pub fn preview_ui_theme_json(theme_sources_json: &str, active_theme: &str) -> String {
    let sources: Vec<serde_json::Value> =
        serde_json::from_str(theme_sources_json).unwrap_or_default();
    let mut ordered_names: Vec<String> = Vec::new();
    let mut palettes: Vec<(String, TokenMap)> = Vec::new();
    let files = collect_theme_compile_inputs(&sources);
    if !files.is_empty() {
        let report = dotzuki_engine_dsl::compiler::compile_files(&files, None);
        for (_, t_json, _) in &report.themes {
            for (t_name, t_tokens) in parse_compiled_theme_json(t_json) {
                if !ordered_names.iter().any(|n| n == &t_name) {
                    ordered_names.push(t_name.clone());
                }
                if let Some(existing) = palettes.iter_mut().find(|(n, _)| n == &t_name) {
                    existing.1 = t_tokens;
                } else {
                    palettes.push((t_name, t_tokens));
                }
            }
        }
    }
    let find_palette = |target: &str| {
        palettes.iter().find(|(n, _)| n == target).or_else(|| {
            palettes
                .iter()
                .find(|(n, _)| n.eq_ignore_ascii_case(target))
        })
    };
    let chosen = {
        let req = active_theme.trim();
        (!req.is_empty())
            .then(|| find_palette(req))
            .flatten()
            .or_else(|| find_palette("default"))
            .or_else(|| find_palette("main"))
            .or_else(|| palettes.first())
    };
    let (name, is_custom, palette) = match chosen {
        Some((n, tokens)) => (Some(n.clone()), true, resolve_ui_panel_palette(tokens)),
        None => (None, false, ResolvedUiPalette::classic()),
    };
    serde_json::json!({
        "name": name,
        "isCustom": is_custom,
        "boxBg": rgba_to_css_hex(palette.box_bg),
        "boxBorder": rgba_to_css_hex(palette.box_border),
        "boxInk": rgba_to_css_hex(palette.box_ink),
        "boxCursor": rgba_to_css_hex(palette.box_cursor),
        "panelBg": rgba_to_css_hex(palette.panel_bg),
        "panelBorder": rgba_to_css_hex(palette.panel_border),
        "panelInk": rgba_to_css_hex(palette.panel_ink),
        "panelMuted": rgba_to_css_hex(palette.panel_muted),
        "panelAccent": rgba_to_css_hex(palette.panel_accent),
    })
    .to_string()
}

/// Recursively convert an editor JSON binding value to a [`DataValue`].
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

// ── DSL (.scene) compile bridge ───────────────────────────────────────────
//
// These exports wrap the `dotzuki-engine-dsl` compiler so the game-editor can
// validate `.scene` files inline (CM6 linter) and show a compiled-JS preview.
//
// They return a **JSON string** rather than a structured `JsValue` so we avoid
// pulling in `serde-wasm-bindgen` (not currently a workspace dependency). The
// TS side calls `JSON.parse` on the result. Shapes:
//   success: { "ok": true,  "js": "<compiled JS or JSON config>" }
//   failure: { "ok": false, "error": "<message>", "line": <n>, "col": <n> }

/// Fixed placeholder path used when compiling from the editor (no real file).
const EDITOR_SCENE_PATH: &str = "editor/script.scene";

/// Parse the leading `line:col:` prefix out of a compiler error string.
///
/// The scene compiler prefixes lexer, parser and semantic errors with their
/// 1-based line and 0-based character column. When no prefix is
/// present we fall back to line 1, col 1 so the diagnostic still anchors
/// somewhere sensible.
fn parse_error_location(err: &str) -> (u32, u32, String) {
    // Only consider the first error (segments are joined with "; ").
    let first = err.split("; ").next().unwrap_or(err);
    let mut parts = first.splitn(3, ':');
    if let (Some(l), Some(c), Some(rest)) = (parts.next(), parts.next(), parts.next()) {
        if let (Ok(line), Ok(col)) = (l.trim().parse::<u32>(), c.trim().parse::<u32>()) {
            return (line, col, rest.trim().to_string());
        }
    }
    (1, 1, err.to_string())
}

/// Build the JSON success payload `{ "ok": true, "<field>": "<output>" }`.
fn dsl_ok_json(field: &str, output: &str) -> String {
    serde_json::json!({ "ok": true, field: output }).to_string()
}

/// Build the JSON failure payload `{ "ok": false, "error", "line", "col" }`.
fn dsl_err_json(err: &str) -> String {
    let (line, col, message) = parse_error_location(err);
    serde_json::json!({
        "ok": false,
        "error": message,
        // Keep the full (possibly multi-error) message available too.
        "raw": err,
        "line": line,
        "col": col,
    })
    .to_string()
}

/// Compile `.scene` DSL source to JavaScript.
///
/// Returns a JSON string (parse with `JSON.parse`):
///   `{ ok: true, js: "<compiled JS>" }` on success
///   `{ ok: false, error, raw, line, col }` on failure
#[wasm_bindgen]
pub fn compile_scene(source: &str) -> String {
    match dotzuki_engine_dsl::compiler::compile_scene_to_js(source, EDITOR_SCENE_PATH) {
        Ok(js) => dsl_ok_json("js", &js),
        Err(e) => dsl_err_json(&e),
    }
}

/// Compile `.scene` DSL source to JavaScript with project-wide `.scene` sources
/// (`project_scenes_json`: `{ "<rel_path>": "<scene_source>", ... }`) so
/// relative `@import "..."` directives resolve identically to `compile_files`.
#[wasm_bindgen]
pub fn compile_scene_in_project(
    source: &str,
    file_path: &str,
    project_scenes_json: &str,
) -> String {
    let effective_path = if file_path.trim().is_empty() {
        EDITOR_SCENE_PATH
    } else {
        file_path.trim()
    };
    let map: std::collections::BTreeMap<String, String> =
        serde_json::from_str(project_scenes_json).unwrap_or_default();
    let pairs: Vec<(String, String)> = map.into_iter().collect();
    match dotzuki_engine_dsl::compiler::compile_scene_to_js_with_sources(
        source,
        effective_path,
        &pairs,
    ) {
        Ok(js) => dsl_ok_json("js", &js),
        Err(e) => dsl_err_json(&e),
    }
}

/// Compile `.scene` DSL source to its `script_config.json` representation.
///
/// Returns a JSON string (parse with `JSON.parse`):
///   `{ ok: true, config: "<compiled JSON config>" }` on success
///   `{ ok: false, error, raw, line, col }` on failure
#[wasm_bindgen]
pub fn compile_scene_config(source: &str) -> String {
    match dotzuki_engine_dsl::config_gen::compile_scene_to_config(source, EDITOR_SCENE_PATH) {
        Ok(config) => dsl_ok_json("config", &config),
        Err(e) => dsl_err_json(&e),
    }
}

/// Compile `.gui` DSL source (screen layout) to v2 ScreenLayout JSON.
///
/// Returns a JSON string (parse with `JSON.parse`):
///   `{ ok: true, kind: "screen", js: "<compiled JSON>" }` for a screen layout
///   `{ ok: true, kind: "components", names: ["Foo", ...] }` for a
///     declarations-only component prelude (a valid `.gui` file with no screen
///     to preview — the editor shows an informational state, not an error)
///   `{ ok: false, error, raw, line, col }` on failure
#[wasm_bindgen]
pub fn compile_screen_source(source: &str) -> String {
    match parse_gui_doc(source) {
        Ok(dotzuki_engine_dsl::ast::Document::Screen(screen)) => {
            match dotzuki_engine_dsl::codegen::json_ui::compile_screen(&screen) {
                Ok(json) => match parse_layout(&json) {
                    Ok(_) => {
                        serde_json::json!({ "ok": true, "kind": "screen", "js": json }).to_string()
                    }
                    Err(e) => dsl_err_json(&format!("layout schema error: {e}")),
                },
                Err(e) => dsl_err_json(&e.to_string()),
            }
        }
        Ok(dotzuki_engine_dsl::ast::Document::Components(decls)) => {
            let names: Vec<&str> = decls.iter().map(|d| d.name.as_str()).collect();
            serde_json::json!({ "ok": true, "kind": "components", "names": names }).to_string()
        }
        Ok(_) => dsl_err_json("expected a screen layout (screen { ... })"),
        Err(e) => dsl_err_json(&e),
    }
}

/// Parse `.gui` source into a DSL [`Document`](dotzuki_engine_dsl::ast::Document),
/// or a `line:col: msg` error string. Shared by [`compile_screen_source`] and
/// [`render_gui`].
fn parse_gui_doc(source: &str) -> Result<dotzuki_engine_dsl::ast::Document, String> {
    let tokens = dotzuki_engine_dsl::lexer::Lexer::new(source, "editor/screen.gui")
        .tokenize()
        .map_err(|errors| {
            errors
                .iter()
                .map(|e| format!("{}:{}: {}", e.line, e.col, e.message))
                .collect::<Vec<_>>()
                .join("; ")
        })?;

    let (doc, parse_errors) = dotzuki_engine_dsl::parser::Parser::new(tokens, source).parse();
    if !parse_errors.is_empty() {
        return Err(parse_errors
            .iter()
            .map(|e| e.to_string())
            .collect::<Vec<_>>()
            .join("; "));
    }

    doc.ok_or_else(|| "parser returned no document".to_string())
}

// ── Battle rules (`rules.ron`) parse & validation bridge ─────────────────
//
// Exposes the authoritative `dotzuki-rules` RON parser + closed-vocabulary
// compiler over JSON strings so `dotzuki-editor` (`pkg-node`) shares the exact
// Rust vocabulary and schema rules instead of maintaining a parallel TS parser.

#[cfg(feature = "project-tools")]
fn ruleset_summary_json(ruleset: &dotzuki_rules::Ruleset) -> serde_json::Value {
    let type_chart: Vec<serde_json::Value> = ruleset
        .type_chart
        .iter()
        .map(|edge| {
            serde_json::json!({
                "atk": edge.atk,
                "def": edge.def,
                "mult": [edge.mult.num, edge.mult.den],
            })
        })
        .collect();

    let effects: Vec<serde_json::Value> = ruleset
        .effects
        .iter()
        .map(|rec| {
            let hook_events: Vec<&str> = rec.hooks.iter().map(|h| h.on.as_str()).collect();
            let mut obj = serde_json::Map::new();
            obj.insert("id".to_string(), serde_json::json!(rec.id));
            obj.insert("kind".to_string(), serde_json::json!(rec.kind.as_str()));
            if let Some(cat) = &rec.category {
                obj.insert("category".to_string(), serde_json::json!(cat));
            }
            if let Some(power) = rec.power {
                obj.insert("power".to_string(), serde_json::json!(power));
            }
            if let Some(acc) = rec.accuracy {
                obj.insert("accuracy".to_string(), serde_json::json!(acc));
            }
            if let Some(mtype) = &rec.mtype {
                obj.insert("type".to_string(), serde_json::json!(mtype));
            }
            obj.insert("hookEvents".to_string(), serde_json::json!(hook_events));
            serde_json::Value::Object(obj)
        })
        .collect();

    serde_json::json!({
        "stats": ruleset.stats,
        "types": ruleset.types,
        "resources": ruleset.resources,
        "type_chart": type_chart,
        "effects": effects,
    })
}

/// Parse and validate a `rules.ron` buffer with the Rust `dotzuki-rules` crate.
///
/// Returns a JSON string:
/// - `{ "ok": true, "parsed": { stats, types, resources, type_chart, effects }, "diagnostics": [] }`
///   when both RON deserialization and closed-vocabulary compilation succeed;
/// - `{ "ok": false, "parsed": { ... }, "diagnostics": ["..."] }` when closed-vocabulary
///   validation fails, or when a balanced `Ruleset(...)` header can still be
///   recovered (including `unparsed_type_entries` / `unparsed_type_chart_entries`
///   when non-zero);
/// - `{ "ok": false, "parsed": null, "diagnostics": ["..."] }` when input is
///   empty or does not start with a balanced `Ruleset(...)` / `(...)` struct.
#[cfg(feature = "project-tools")]
#[wasm_bindgen]
pub fn parse_rules_ron(source: &str) -> String {
    if source.trim().is_empty() {
        return serde_json::json!({
            "ok": false,
            "parsed": serde_json::Value::Null,
            "diagnostics": ["rules.ron is empty — expected Ruleset(...)"],
        })
        .to_string();
    }
    match dotzuki_rules::Ruleset::from_ron(source) {
        Ok(ruleset) => {
            let parsed = ruleset_summary_json(&ruleset);
            match dotzuki_rules::CompiledRuleset::validate_self_contained(&ruleset) {
                Ok(_) => serde_json::json!({
                    "ok": true,
                    "parsed": parsed,
                    "diagnostics": [],
                })
                .to_string(),
                Err(err) => serde_json::json!({
                    "ok": false,
                    "parsed": parsed,
                    "diagnostics": [err.to_string()],
                })
                .to_string(),
            }
        }
        Err(err) => {
            let parsed = dotzuki_rules::extract_ruleset_header_fallback(source).map(|fb| {
                let edges: Vec<serde_json::Value> = fb
                    .type_chart
                    .into_iter()
                    .map(|edge| {
                        serde_json::json!({
                            "atk": edge.atk,
                            "def": edge.def,
                            "mult": [edge.mult.num, edge.mult.den],
                        })
                    })
                    .collect();
                let mut obj = serde_json::Map::new();
                obj.insert("stats".to_string(), serde_json::json!(fb.stats));
                obj.insert("types".to_string(), serde_json::json!(fb.types));
                obj.insert("resources".to_string(), serde_json::json!(fb.resources));
                obj.insert("type_chart".to_string(), serde_json::json!(edges));
                obj.insert("effects".to_string(), serde_json::json!([]));
                if fb.unparsed_type_entries > 0 {
                    obj.insert(
                        "unparsed_type_entries".to_string(),
                        serde_json::json!(fb.unparsed_type_entries),
                    );
                }
                if fb.unparsed_type_chart_entries > 0 {
                    obj.insert(
                        "unparsed_type_chart_entries".to_string(),
                        serde_json::json!(fb.unparsed_type_chart_entries),
                    );
                }
                serde_json::Value::Object(obj)
            });
            serde_json::json!({
                "ok": false,
                "parsed": parsed,
                "diagnostics": [err.to_string()],
            })
            .to_string()
        }
    }
}

/// Validate a `rules.ron` buffer against the Rust `dotzuki-rules` schema and
/// closed-vocabulary compiler.
///
/// Returns `{ "ok": true, "diagnostics": [] }` or `{ "ok": false, "diagnostics": ["..."] }`.
#[cfg(feature = "project-tools")]
#[wasm_bindgen]
pub fn validate_rules_ron(source: &str) -> String {
    if source.trim().is_empty() {
        return serde_json::json!({
            "ok": false,
            "diagnostics": ["rules.ron is empty — expected Ruleset(...)"],
        })
        .to_string();
    }
    let diagnostics: Vec<String> = match dotzuki_rules::Ruleset::from_ron(source) {
        Ok(ruleset) => match dotzuki_rules::CompiledRuleset::validate_self_contained(&ruleset) {
            Ok(_) => Vec::new(),
            Err(err) => vec![err.to_string()],
        },
        Err(err) => vec![err.to_string()],
    };
    serde_json::json!({
        "ok": diagnostics.is_empty(),
        "diagnostics": diagnostics,
    })
    .to_string()
}

#[cfg(feature = "project-tools")]
fn check_project_error_json(msg: String) -> String {
    serde_json::json!({
        "ok": false,
        "project_name": "",
        "error": msg,
        "total_errors": 1,
        "total_warnings": 0,
        "dsl_diagnostics": [msg],
        "battle_diagnostics": [],
        "data_diagnostics": [],
        "map_diagnostics": [],
        "scene_diagnostics": [],
        "warnings": [],
    })
    .to_string()
}

/// Run full VFS-backed `dotzuki check` diagnostics across an in-memory project
/// snapshot (`files_b64_json`: `{ "<project_rel_posix_path>": "<base64_bytes>", ... }`).
///
/// Returns a JSON string matching `dotzuki_runner::check::DiagnosticsJson`
/// (`{ ok, project_name, total_errors, total_warnings, dsl_diagnostics, battle_diagnostics,
///     data_diagnostics, map_diagnostics, scene_diagnostics, warnings }`).
#[cfg(feature = "project-tools")]
#[wasm_bindgen]
pub fn check_project_files(files_b64_json: &str, strict: bool) -> String {
    use base64::Engine as _;
    let raw_map: std::collections::HashMap<String, String> =
        match serde_json::from_str(files_b64_json) {
            Ok(m) => m,
            Err(e) => {
                return check_project_error_json(format!("invalid files_b64_json payload: {e}"));
            }
        };
    let mut decoded = std::collections::HashMap::with_capacity(raw_map.len());
    for (rel_path, b64) in raw_map {
        match base64::engine::general_purpose::STANDARD.decode(b64.as_bytes()) {
            Ok(bytes) => {
                if let Some(norm) = dotzuki_runner::check::normalize_rel_posix(&rel_path) {
                    decoded.insert(norm, bytes);
                }
            }
            Err(e) => {
                return check_project_error_json(format!("invalid base64 for '{rel_path}': {e}"));
            }
        }
    }
    let mem = dotzuki_runner::MemoryFiles::new(decoded);
    match dotzuki_runner::check::diagnose_files(&mem, strict) {
        Ok(diags) => serde_json::to_string(&diags.to_json_summary())
            .unwrap_or_else(|e| check_project_error_json(e.to_string())),
        Err(err) => check_project_error_json(format!("{err:#}")),
    }
}

/// Rewrite `types: [...]` and `type_chart: [...]` inside `existing_ron` using
/// the authoritative Rust `dotzuki-rules` comment-preserving span patcher.
///
/// Returns `{ "ok": true, "ron": "..." }` or `{ "ok": false, "error": "..." }`.
#[cfg(feature = "project-tools")]
#[wasm_bindgen]
pub fn update_type_chart_ron(existing_ron: &str, types_json: &str, edges_json: &str) -> String {
    let types: Vec<String> = match serde_json::from_str(types_json) {
        Ok(v) => v,
        Err(e) => {
            return serde_json::json!({ "ok": false, "error": format!("invalid types_json: {e}") })
                .to_string();
        }
    };
    let raw_edges: Vec<serde_json::Value> = match serde_json::from_str(edges_json) {
        Ok(v) => v,
        Err(e) => {
            return serde_json::json!({ "ok": false, "error": format!("invalid edges_json: {e}") })
                .to_string();
        }
    };
    let mut edges = Vec::with_capacity(raw_edges.len());
    for raw in raw_edges {
        let Some(atk) = raw.get("atk").and_then(serde_json::Value::as_str) else {
            return serde_json::json!({ "ok": false, "error": "edge missing string 'atk'" })
                .to_string();
        };
        let Some(def) = raw.get("def").and_then(serde_json::Value::as_str) else {
            return serde_json::json!({ "ok": false, "error": "edge missing string 'def'" })
                .to_string();
        };
        let Some(mult_arr) = raw.get("mult").and_then(serde_json::Value::as_array) else {
            return serde_json::json!({ "ok": false, "error": "edge missing [num, den] 'mult'" })
                .to_string();
        };
        if mult_arr.len() != 2 {
            return serde_json::json!({ "ok": false, "error": "edge 'mult' must have 2 elements" })
                .to_string();
        }
        let (Some(num), Some(den)) = (mult_arr[0].as_u64(), mult_arr[1].as_u64()) else {
            return serde_json::json!({ "ok": false, "error": "edge 'mult' values must be non-negative integers" })
                .to_string();
        };
        if num > u64::from(u32::MAX) || den > u64::from(u32::MAX) {
            return serde_json::json!({
                "ok": false,
                "error": format!("edge 'mult' values [{num}, {den}] exceed u32::MAX"),
            })
            .to_string();
        }
        if den == 0 {
            return serde_json::json!({
                "ok": false,
                "error": format!("edge 'mult' denominator cannot be zero for {atk} -> {def}"),
            })
            .to_string();
        }
        edges.push(dotzuki_rules::TypeChartEntry {
            atk: atk.to_string(),
            def: def.to_string(),
            mult: dotzuki_rules::Rational {
                num: num as u32,
                den: den as u32,
            },
        });
    }
    match dotzuki_rules::update_type_chart_in_ron(existing_ron, &types, &edges) {
        Ok(ron) => serde_json::json!({ "ok": true, "ron": ron }).to_string(),
        Err(err) => serde_json::json!({ "ok": false, "error": err.to_string() }).to_string(),
    }
}

/// Generate the canonical zero-Rust project skeleton (`.dotzuki-editor.json`,
/// directories, `assets/scenes/main.scene`, and `README.md`) from
/// `dotzuki_runner::scaffold::build_project_skeleton`.
#[cfg(feature = "project-tools")]
#[wasm_bindgen]
pub fn scaffold_skeleton_json(opts_json: &str) -> String {
    let opts: dotzuki_runner::scaffold::SkeletonOptions = match serde_json::from_str(opts_json) {
        Ok(v) => v,
        Err(e) => {
            return serde_json::json!({ "ok": false, "error": format!("invalid SkeletonOptions: {e}") })
                .to_string();
        }
    };
    let sk = match dotzuki_runner::scaffold::build_project_skeleton(&opts) {
        Ok(s) => s,
        Err(err) => {
            return serde_json::json!({ "ok": false, "error": err }).to_string();
        }
    };
    serde_json::json!({
        "ok": true,
        "config": sk.config,
        "dirs": sk.dirs,
        "files": sk.files,
    })
    .to_string()
}

/// Run shared VFS-backed project queries (`list_scenes`, `scan_flags`,
/// `discover_dsl_dirs`, `list_map_objects`, `validate_record`) from
/// `dotzuki_runner::project_query`.
#[cfg(feature = "project-tools")]
#[wasm_bindgen]
pub fn query_project_json(files_b64_json: &str, op: &str, arg_json: &str) -> String {
    use base64::Engine as _;
    match op {
        "validate_record" => {
            let payload: serde_json::Value = match serde_json::from_str(arg_json) {
                Ok(v) => v,
                Err(e) => {
                    return serde_json::json!({ "ok": false, "error": format!("invalid arg_json: {e}") })
                        .to_string();
                }
            };
            let record = payload.get("record").unwrap_or(&serde_json::Value::Null);
            let required: Vec<String> = payload
                .get("required")
                .and_then(serde_json::Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(serde_json::Value::as_str)
                        .map(ToString::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let errors = dotzuki_runner::project_query::validate_record(record, &required);
            return serde_json::json!({ "ok": errors.is_empty(), "errors": errors }).to_string();
        }
        "list_scenes" | "scan_flags" | "discover_dsl_dirs" | "list_map_objects" => {}
        other => {
            return serde_json::json!({ "ok": false, "error": format!("unknown query op: {other}") })
                .to_string();
        }
    }

    let raw_map: std::collections::HashMap<String, String> = match serde_json::from_str(
        files_b64_json,
    ) {
        Ok(m) => m,
        Err(e) => {
            return serde_json::json!({ "ok": false, "error": format!("invalid files_b64_json: {e}") })
                .to_string();
        }
    };
    let mut decoded = std::collections::HashMap::with_capacity(raw_map.len());
    for (rel_path, b64) in raw_map {
        let bytes = match base64::engine::general_purpose::STANDARD.decode(b64.as_bytes()) {
            Ok(b) => b,
            Err(e) => {
                return serde_json::json!({
                    "ok": false,
                    "error": format!("invalid base64 for '{rel_path}': {e}"),
                })
                .to_string();
            }
        };
        let Some(norm) = dotzuki_runner::check::normalize_rel_posix(&rel_path) else {
            return serde_json::json!({
                "ok": false,
                "error": format!("invalid relative file path '{rel_path}'"),
            })
            .to_string();
        };
        decoded.insert(norm, bytes);
    }
    let mem = dotzuki_runner::MemoryFiles::new(decoded);
    let manifest = match dotzuki_runner::project_query::load_manifest_from_vfs(&mem) {
        Ok(m) => m,
        Err(e) => {
            return serde_json::json!({ "ok": false, "error": format!("failed to read manifest: {e}") })
                .to_string();
        }
    };
    match op {
        "list_scenes" => {
            let scenes = dotzuki_runner::project_query::list_scenes(&mem, &manifest);
            serde_json::json!({ "ok": true, "scenes": scenes }).to_string()
        }
        "scan_flags" => {
            let flags = dotzuki_runner::project_query::scan_flags(&mem, &manifest);
            serde_json::json!({ "ok": true, "flags": flags }).to_string()
        }
        "discover_dsl_dirs" => {
            let dirs = dotzuki_runner::project_query::discover_dsl_dirs(&manifest);
            serde_json::json!({ "ok": true, "dirs": dirs }).to_string()
        }
        "list_map_objects" => {
            let parsed_arg: serde_json::Value = match serde_json::from_str(arg_json) {
                Ok(v) => v,
                Err(e) => {
                    return serde_json::json!({ "ok": false, "error": format!("invalid arg_json: {e}") })
                        .to_string();
                }
            };
            let map_id = match &parsed_arg {
                serde_json::Value::String(s) => s.as_str(),
                serde_json::Value::Object(obj) => {
                    match obj.get("mapId").and_then(serde_json::Value::as_str) {
                        Some(s) => s,
                        None => {
                            return serde_json::json!({
                            "ok": false,
                            "error": "list_map_objects expects a map id string or { \"mapId\": \"...\" }",
                        })
                        .to_string();
                        }
                    }
                }
                _ => {
                    return serde_json::json!({
                        "ok": false,
                        "error": "list_map_objects expects a map id string or { \"mapId\": \"...\" }",
                    })
                    .to_string();
                }
            };
            match dotzuki_runner::project_query::list_map_objects(&mem, &manifest, map_id) {
                Ok(objects) => serde_json::json!({ "ok": true, "objects": objects }).to_string(),
                Err(e) => serde_json::json!({ "ok": false, "error": e.to_string() }).to_string(),
            }
        }
        _ => unreachable!(),
    }
}

#[cfg(all(test, feature = "project-tools"))]
mod rules_ron_bridge_tests {
    use super::*;

    #[test]
    fn parse_rules_ron_handles_escapes_unnamed_struct_explicit_options_and_on_miss() {
        let src = r###"/* Leading block comment /* nested */ types: ["Ghost"] */
(
    stats: ["hp", "atk", "def", "spd"],
    types: ["\u{706b}", "\x49ce", r#"Light"#, "King\'s"],
    resources: ["mp"],
    type_chart: [
        (def: "\x49ce", atk: "\u{706b}", mult: [2, 1]),
    ],
    effects: [
        Effect(
            id: "jump-kick",
            kind: Move,
            category: Some("physical"),
            type: Some("\u{706b}"),
            power: Some(50),
            accuracy: None,
            cost: [Cost(resource: "mp", amount: 4)],
            hooks: [
                Hook(on: "OnMiss", do: [DamageFraction(target: Source, num: 1, den: 8)]),
                Hook(on: "Custom(7)", do: [ApplyTypeChart]),
            ],
        ),
    ],
)"###;
        let out: serde_json::Value = serde_json::from_str(&parse_rules_ron(src)).unwrap();
        assert_eq!(out["ok"], true, "unexpected failure: {out}");
        assert_eq!(
            out["parsed"]["types"],
            serde_json::json!(["火", "Ice", "Light", "King's"])
        );
        assert_eq!(
            out["parsed"]["type_chart"],
            serde_json::json!([{ "atk": "火", "def": "Ice", "mult": [2, 1] }])
        );
        assert_eq!(out["parsed"]["effects"][0]["id"], "jump-kick");
        assert_eq!(out["parsed"]["effects"][0]["category"], "physical");
        assert_eq!(out["parsed"]["effects"][0]["type"], "火");
        assert_eq!(out["parsed"]["effects"][0]["power"], 50);
        assert_eq!(
            out["parsed"]["effects"][0]["hookEvents"],
            serde_json::json!(["OnMiss", "Custom(7)"])
        );
    }

    #[test]
    fn validate_rules_ron_rejects_unknown_fields_missing_fields_and_vocab_errors() {
        let cases = [
            (
                "Ruleset(effects: [Effect(id: \"x\", kind: Move, hooks: [Hook()])])",
                "on",
            ),
            (
                "Ruleset(effects: [Effect(id: \"x\", kind: Move, hooks: [Hook(on: \"Residual\", bogus: 1)])])",
                "bogus",
            ),
            (
                "Ruleset(types: [\"Fire\", \"Ice\"], type_chart: [(atk: \"Fire\", def: \"Ice\", bogus: 1)])",
                "bogus",
            ),
            (
                "Ruleset(effects: [Effect(id: \"x\", kind: Move, hooks: [Hook(on: \"Residual\", chance: [1, 0])])])",
                "denominator must be > 0",
            ),
            (
                "Ruleset(resources: [\"mp\"], effects: [Effect(id: \"x\", kind: Move, cost: [Cost(resource: \"mp\")])])",
                "amount",
            ),
            (
                "Ruleset(stats: [\"atk\"], effects: [Effect(id: \"x\", kind: Move, hooks: [Hook(on: \"BeforeMove\", do: [Boost(stat: \"atk\")])])])",
                "stages",
            ),
            (
                "Ruleset(effects: [Effect(id: \"x\", kind: Move, hooks: [Hook(on: \"DamagingHit\", do: [InflictStatus(status: \"ghost-curse\", target: Target)])])])",
                "ghost-curse",
            ),
        ];
        for (ron, expected) in cases {
            let res: serde_json::Value = serde_json::from_str(&validate_rules_ron(ron)).unwrap();
            assert_eq!(res["ok"], false, "expected rejection for: {ron}");
            let msg = res["diagnostics"][0].as_str().unwrap_or("");
            assert!(
                msg.contains(expected),
                "expected `{expected}` in `{msg}` for `{ron}`"
            );
        }
    }
}

#[cfg(test)]
mod render_gui_tests {
    use super::*;

    /// End-to-end smoke test of the generic editor preview path: compile a wuxia
    /// `.gui`, inject the parchment theme, bind list rows, render at 426×240, and
    /// assert real (non-background) pixels were drawn.
    #[test]
    fn render_gui_draws_themed_proportional_layout() {
        let src = r##"screen Party {
  text("队伍") { rect = {tx: 2, ty: 1, tw: 20, th: 2} color = "#F0D070" }
  flex_list("{members}") {
    rect = {tx: 2, ty: 4, tw: 50, th: 22}
    item_layout = [
      {field: "name", width: 26, align: "left"},
      {field: "hp", width: 13, align: "right"}
    ]
    padding = {top: 0, left: 0}
    gap = 1
    selected = "{cursor}"
    cursor = {tile: 223, position: "left"}
  }
}"##;
        let theme = r##"{"bg_color":"#18140F","default_font":"default","text_mode":"proportional","ink":"#F4ECD8","cursor_color":"#F0D070"}"##;
        let data = r##"{"members":[["陈墨  [土]主角","气血120"],["吕醉仙  [火]侠客","气血130"]],"cursor":0}"##;

        let bytes = render_gui(src, 426, 240, theme, data, 1);
        assert_eq!(bytes.len(), 426 * 240 * 4, "RGBA buffer size");

        // Background is #18140F; require a meaningful number of ink/cursor pixels.
        let non_bg = bytes
            .chunks_exact(4)
            .filter(|p| p[0..3] != [0x18, 0x14, 0x0F])
            .count();
        assert!(non_bg > 200, "expected drawn glyph pixels, got {non_bg}");
    }

    /// Bad source compiles to nothing → empty buffer (editor shows blank, no panic).
    #[test]
    fn render_gui_bad_source_is_empty() {
        assert!(render_gui("not a screen", 100, 100, "", "{}", 0).is_empty());
    }

    /// A declarations-only component prelude is a valid `.gui` file:
    /// `compile_screen_source` reports it as `kind: "components"` (not an error)
    /// so the editor can show an informational state instead of
    /// "expected a screen layout (screen { ... })".
    #[test]
    fn compile_screen_source_accepts_component_prelude() {
        let src = r##"component HpGauge {
  current: int required
  max: int required
  color: color
}

component NamePlate {
  title: string required
}"##;
        let raw = compile_screen_source(src);
        let parsed: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(
            parsed["ok"], true,
            "component prelude must not be an error: {raw}"
        );
        assert_eq!(parsed["kind"], "components");
        assert_eq!(parsed["names"], serde_json::json!(["HpGauge", "NamePlate"]));
        // Nothing to render — empty buffer, and no error logged.
        assert!(render_gui(src, 100, 100, "", "{}", 0).is_empty());
    }

    /// Screen sources keep the original success shape, plus `kind: "screen"`.
    #[test]
    fn compile_screen_source_marks_screens() {
        let raw = compile_screen_source(
            r##"screen Main { text("hi") { rect = {tx: 1, ty: 1, tw: 4, th: 1} } }"##,
        );
        let parsed: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(parsed["ok"], true, "screen must compile: {raw}");
        assert_eq!(parsed["kind"], "screen");
        assert!(parsed["js"].as_str().unwrap().contains("\"screen\""));
    }

    #[test]
    fn preview_ui_theme_json_matches_shared_panel_palette_math() {
        let src = serde_json::json!([
            "@theme dark { panel_bg = \"#000000\" ink = \"#ffffff\" accent = \"#38bdf8\" }"
        ])
        .to_string();
        let out: serde_json::Value =
            serde_json::from_str(&preview_ui_theme_json(&src, "dark")).unwrap();
        assert_eq!(out["isCustom"], true);
        assert_eq!(out["name"], "dark");
        // parse_bg_color maps "#000000" to Game Boy INK_BLACK (#202020), and
        // mix_rgba(white=#ffffff, INK_BLACK=#202020, 96) = (255*159 + 32*96)/255 = 171 (0xab).
        assert_eq!(out["panelBg"], "#202020");
        assert_eq!(out["panelInk"], "#ffffff");
        assert_eq!(out["panelMuted"], "#ababab");
        assert_eq!(out["panelAccent"], "#38bdf8");

        let custom_src =
            serde_json::json!(["@theme slate { panel_bg = \"#101020\" ink = \"#ffffff\" }"])
                .to_string();
        let slate: serde_json::Value =
            serde_json::from_str(&preview_ui_theme_json(&custom_src, "slate")).unwrap();
        assert_eq!(slate["panelBg"], "#101020");

        let classic: serde_json::Value =
            serde_json::from_str(&preview_ui_theme_json("[]", "")).unwrap();
        assert_eq!(classic["isCustom"], false);
        assert_eq!(classic["panelBg"], "#282838");

        // Inline `.scene` @theme blocks must compile as ext="scene" instead of
        // wrapping `game_scene` inside `game_scene _auto { ... }` (H2).
        let scene_src = serde_json::json!([
            { "path": "assets/scenes/town.scene", "source": "game_scene Town { @theme inline_dawn { panel_bg = \"#101020\" } }" }
        ])
        .to_string();
        let inline: serde_json::Value =
            serde_json::from_str(&preview_ui_theme_json(&scene_src, "inline_dawn")).unwrap();
        assert_eq!(inline["isCustom"], true);
        assert_eq!(inline["name"], "inline_dawn");
        assert_eq!(inline["panelBg"], "#101020");

        // Zero-padded ordering keeps source #10 overriding source #2 (N3).
        let many: Vec<serde_json::Value> = (0..12)
            .map(|i| serde_json::json!(format!("@theme dup {{ panel_bg = \"#{i:02x}0000\" }}")))
            .collect();
        let ordered: serde_json::Value = serde_json::from_str(&preview_ui_theme_json(
            &serde_json::to_string(&many).unwrap(),
            "dup",
        ))
        .unwrap();
        assert_eq!(ordered["panelBg"], "#0b0000");
    }

    #[test]
    fn render_gui_expands_theme_sources_tokens_for_editor_preview() {
        let src = r##"screen BadgePreview: twilight {
  pixel_rect {
    rect = {tx: 0, ty: 0, tw: 4, th: 4}
    px = 4
    py = 4
    pw = 16
    ph = 16
    color = "@theme.accent"
  }
}"##;
        let theme_payload = serde_json::json!({
            "active_theme": "twilight",
            "theme_sources": [
                r##"@theme twilight {
  surface = "#102030"
  accent = "#ff4488"
}"##
            ]
        })
        .to_string();

        let bytes = render_gui(src, 64, 64, &theme_payload, "{}", 0);
        assert_eq!(bytes.len(), 64 * 64 * 4);
        let has_accent = bytes
            .chunks_exact(4)
            .any(|px| px[0] == 0xFF && px[1] == 0x44 && px[2] == 0x88 && px[3] == 0xFF);
        assert!(
            has_accent,
            "render_gui must expand @theme.accent from theme_sources in editor preview"
        );
    }

    #[cfg(feature = "project-tools")]
    #[test]
    fn check_project_files_errors_keep_full_diagnostics_schema() {
        for bad_input in ["not-json", r#"{"files":{}}"#] {
            let raw = check_project_files(bad_input, false);
            let parsed: serde_json::Value = serde_json::from_str(&raw).unwrap();
            assert_eq!(parsed["ok"], false);
            assert_eq!(parsed["project_name"], "");
            assert!(parsed["error"].as_str().is_some_and(|s| !s.is_empty()));
            for array_key in [
                "dsl_diagnostics",
                "battle_diagnostics",
                "data_diagnostics",
                "map_diagnostics",
                "scene_diagnostics",
                "warnings",
            ] {
                assert!(
                    parsed[array_key].is_array(),
                    "error payload must include `{array_key}` array: {raw}"
                );
            }
        }
    }
}
