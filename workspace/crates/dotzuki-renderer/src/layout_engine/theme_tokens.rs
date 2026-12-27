//! Shared `@theme` token parsing, `@theme.<key>` / `theme.<key>` layout JSON
//! expansion, and [`Theme`] synthesis used across both `dotzuki-runner` and
//! `dotzuki-web`'s editor `.gui` preview (`no_std` + `alloc` clean).

use alloc::string::String;
use alloc::string::ToString;
use alloc::vec::Vec;
use dotzuki_engine::hash::HashMap;
use serde_json::Value;

use crate::layout_engine::types::{TextMode, Theme};

/// Flat `@theme` key → string value map.
pub type TokenMap = HashMap<String, String>;

/// Look up the first non-empty token matching any key in `keys` (exact match
/// first, then ASCII case-insensitive match).
pub fn pick_token<'a>(tokens: &'a TokenMap, keys: &[&str]) -> Option<&'a str> {
    for &key in keys {
        if let Some(v) = tokens.get(key).map(String::as_str).map(str::trim) {
            if !v.is_empty() {
                return Some(v);
            }
        }
        if let Some((_, v)) = tokens
            .iter()
            .find(|(k, v)| k.eq_ignore_ascii_case(key) && !v.trim().is_empty())
        {
            return Some(v.trim());
        }
    }
    None
}

/// Parse compiled `@theme` JSON (either an array `[{"name", "tokens"}, ...]`
/// or a single `{"name", "tokens"}` object) into `(name, TokenMap)` pairs.
pub fn parse_compiled_theme_json(json: &str) -> Vec<(String, TokenMap)> {
    let Ok(val) = serde_json::from_str::<Value>(json) else {
        return Vec::new();
    };
    parse_compiled_theme_value(&val)
}

/// Parse compiled `@theme` JSON from an already-parsed [`Value`].
pub fn parse_compiled_theme_value(val: &Value) -> Vec<(String, TokenMap)> {
    let mut out = Vec::new();
    match val {
        Value::Array(arr) => {
            for item in arr {
                if let Some(parsed) = parse_single_theme_obj(item) {
                    out.push(parsed);
                }
            }
        }
        Value::Object(_) => {
            if let Some(parsed) = parse_single_theme_obj(val) {
                out.push(parsed);
            }
        }
        _ => {}
    }
    out
}

fn parse_single_theme_obj(item: &Value) -> Option<(String, TokenMap)> {
    let name = item.get("name")?.as_str()?.trim().to_string();
    if name.is_empty() {
        return None;
    }
    let tokens_obj = item.get("tokens")?.as_object()?;
    let mut tokens = TokenMap::default();
    for (k, v) in tokens_obj {
        let s = match v {
            Value::String(s) => s.clone(),
            Value::Number(n) => n.to_string(),
            Value::Bool(b) => b.to_string(),
            _ => continue,
        };
        tokens.insert(k.clone(), s);
    }
    Some((name, tokens))
}

/// Recursively expand `"@theme.<key>"` and `"theme.<key>"` string values in a
/// compiled `.gui` JSON document against `tokens`.
pub fn expand_theme_tokens(node: &mut Value, tokens: &TokenMap) {
    if tokens.is_empty() {
        return;
    }
    match node {
        Value::String(s) => {
            if let Some(key) = s
                .strip_prefix("@theme.")
                .or_else(|| s.strip_prefix("theme."))
            {
                if let Some(val) = tokens.get(key).or_else(|| {
                    tokens
                        .iter()
                        .find(|(k, _)| k.eq_ignore_ascii_case(key))
                        .map(|(_, v)| v)
                }) {
                    *s = val.clone();
                }
            }
        }
        Value::Array(arr) => {
            for item in arr {
                expand_theme_tokens(item, tokens);
            }
        }
        Value::Object(map) => {
            for (_, v) in map {
                expand_theme_tokens(v, tokens);
            }
        }
        _ => {}
    }
}

/// Synthesize a layout-engine [`Theme`] from `@theme` tokens.
pub fn synthesize_layout_theme(tokens: &TokenMap) -> Theme {
    let bg_str = pick_token(tokens, &["panel_bg", "surface", "background", "bg_color"]);
    let border_str = pick_token(
        tokens,
        &["panel_border", "border", "primary", "ink", "text"],
    );
    let ink_str = pick_token(tokens, &["ink", "text"]);
    let accent_str = pick_token(tokens, &["cursor_color", "cursor", "accent", "primary"]);
    let screen_bg_str = pick_token(tokens, &["bg_color", "background", "surface"]);

    let text_mode = match pick_token(tokens, &["text_mode"]) {
        Some(m) if m.eq_ignore_ascii_case("proportional") => TextMode::Proportional,
        _ => TextMode::Tile,
    };
    let mut lt = Theme::default();
    lt.bg_color = screen_bg_str.unwrap_or("#FFFFFF").to_string();
    if let Some(font) = pick_token(tokens, &["default_font", "font"]) {
        lt.default_font = font.to_string();
    }
    lt.text_mode = text_mode;
    lt.ink = ink_str.map(str::to_string);
    lt.panel_bg = bg_str.map(str::to_string);
    lt.panel_border = border_str.map(str::to_string);
    lt.cursor_color = accent_str.map(str::to_string);
    lt
}

/// Merge `base` into `target`: replaces `target` wholesale when
/// `!has_explicit_theme`, or fills unset optional fields when `target` came
/// from an explicit `"theme": {...}` block.
pub fn merge_theme_defaults(target: &mut Theme, base: &Theme, has_explicit_theme: bool) {
    if !has_explicit_theme {
        *target = base.clone();
        return;
    }
    if target.ink.is_none() {
        target.ink.clone_from(&base.ink);
    }
    if target.panel_bg.is_none() {
        target.panel_bg.clone_from(&base.panel_bg);
    }
    if target.panel_border.is_none() {
        target.panel_border.clone_from(&base.panel_border);
    }
    if target.cursor_color.is_none() {
        target.cursor_color.clone_from(&base.cursor_color);
    }
}
