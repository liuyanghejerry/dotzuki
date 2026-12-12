// Link responsive roots after all input files have been compiled. In
// particular, the GUI may sort before the .style and .theme it references.
use crate::compiler::CompileReport;
use serde_json::Value;
use std::collections::BTreeMap;

type Definitions = BTreeMap<String, Value>;

fn definitions(files: &[(String, String, String)], key: &str) -> Definitions {
    let mut defs = Definitions::new();
    for (_, json, _) in files {
        if let Ok(entries) = serde_json::from_str::<Vec<Value>>(json) {
            for entry in entries {
                if let Some(name) = entry["name"].as_str() {
                    defs.insert(name.to_owned(), entry[key].clone());
                }
            }
        }
    }
    defs
}

fn link(
    node: &mut Value,
    styles: &Definitions,
    palette: Option<&Value>,
    root: bool,
) -> Result<(), String> {
    if root {
        if !matches!(
            node["region"].as_str(),
            Some("scene" | "controls" | "details")
        ) {
            return Err("region must be scene, controls or details".into());
        }
    } else if node.get("region").is_some() {
        return Err("only a screen root can select a region".into());
    }
    if let Some(style) = node["style"].as_str() {
        let defaults = styles
            .get(style)
            .and_then(Value::as_object)
            .ok_or_else(|| format!("unknown responsive style '{style}'"))?;
        for (k, v) in defaults {
            node.as_object_mut()
                .unwrap()
                .entry(k.clone())
                .or_insert_with(|| v.clone());
        }
    }
    for (key, value) in node.as_object_mut().unwrap() {
        if key == "children" {
            for child in value.as_array_mut().ok_or("invalid children")? {
                link(child, styles, palette, false)?;
            }
        } else if let Some(token) = value.as_str().and_then(|s| s.strip_prefix("theme.")) {
            *value = palette
                .and_then(|p| p.get(token))
                .cloned()
                .ok_or_else(|| format!("missing theme token '{token}'"))?;
        }
    }
    for dimension in ["width", "height"] {
        if let Some(value) = node.get(dimension) {
            let percent = value
                .as_str()
                .and_then(|s| s.strip_suffix('%'))
                .and_then(|s| s.parse::<f32>().ok());
            if !value.as_f64().is_some_and(|n| n >= 0.)
                && !percent.is_some_and(|p| p.is_finite() && p >= 0.)
            {
                return Err(format!(
                    "{dimension} must be a non-negative number or percentage"
                ));
            }
        }
    }
    for key in [
        "onClick",
        "on_hold",
        "on_swipe",
        "on_drag",
        "on_pinch",
        "font",
        "color",
        "background",
    ] {
        if node.get(key).is_some_and(|v| !v.is_string()) {
            return Err(format!("{key} must be a string"));
        }
    }
    if node.get("when").is_some_and(|v| {
        !matches!(
            v.as_str(),
            Some("portrait" | "landscape" | "tabletop" | "wide" | "compact")
        )
    }) {
        return Err("invalid responsive condition".into());
    }
    if let Some(layout) = node.get("layout") {
        if !matches!(
            layout.as_str(),
            Some("row" | "column" | "grid" | "anchor" | "flex")
        ) {
            return Err(format!("invalid layout {layout}"));
        }
    }
    if node.get("columns").is_some_and(|v| {
        !v.as_f64()
            .is_some_and(|n| (1.0..=128.0).contains(&n) && n.fract() == 0.)
    }) {
        return Err("columns must be a positive integer up to 128".into());
    }
    Ok(())
}

pub(crate) fn resolve(report: &mut CompileReport) {
    if !report
        .ui_layouts
        .iter()
        .any(|(_, j, _)| j.contains("\"responsive\""))
    {
        return;
    }
    let styles = definitions(&report.styles, "properties");
    let themes = definitions(&report.themes, "tokens");
    for (name, json, source) in &mut report.ui_layouts {
        let Ok(mut doc) = serde_json::from_str::<Value>(json) else {
            continue;
        };
        let palette = doc["palette_name"].as_str().and_then(|s| themes.get(s));
        let Some(nodes) = doc.get_mut("responsive").and_then(Value::as_array_mut) else {
            continue;
        };
        for node in nodes {
            if let Err(e) = link(node, &styles, palette, true) {
                report.diagnostics.push(format!("{source} ({name}): {e}"));
            }
        }
        *json = serde_json::to_string_pretty(&doc).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compiler::compile_files;
    #[test]
    fn invalid_geometry_is_reported_at_compile_time() {
        for invalid in [
            r#"width = "wide""#,
            r#"when = "portriat""#,
            "columns = 0",
            "on_hold = 2",
        ] {
            let report = compile_files(
                &[(
                    "gui".into(),
                    "ui.gui".into(),
                    format!(r#"screen HUD {{ container {{ region = "scene" {invalid} }} }}"#),
                )],
                None,
            );
            assert!(!report.diagnostics.is_empty(), "{invalid}");
        }
    }

    #[test]
    fn responsive_styles_link_independent_of_file_order() {
        let files = vec![
            (
                "gui".into(),
                "a.gui".into(),
                r#"screen Hud: sea {
  container { region = "controls" layout = "grid" columns = 2
    button(@t("OK","确定")) { style = "primary" on_click = "a" }
  }
}"#
                .into(),
            ),
            (
                "style".into(),
                "b.style".into(),
                r#"@style base { min_touch = 50 }
@style primary: base { color = "theme.ink" }"#
                    .into(),
            ),
            (
                "theme".into(),
                "c.theme".into(),
                r##"@theme sea { ink = "#123456" }"##.into(),
            ),
        ];
        let report = compile_files(&files, None);
        assert!(report.diagnostics.is_empty(), "{:?}", report.diagnostics);
        let doc: Value = serde_json::from_str(&report.ui_layouts[0].1).unwrap();
        let b = &doc["responsive"][0]["children"][0];
        assert_eq!(b["min_touch"].as_f64(), Some(50.));
        assert_eq!(b["color"], "#123456");
        assert_eq!(b["onClick"], "a");
        assert_eq!(b["value"]["zh"], "确定");
        assert!(doc["elements"].as_array().unwrap().is_empty());
        assert!(!compile_files(&files[..1], None).diagnostics.is_empty());
    }
}
