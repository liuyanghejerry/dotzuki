//! Shared VFS-backed project query and validation helpers used by
//! `dotzuki-editor` (`dotzuki-web/pkg-node`) and available to native CLI/tooling
//! consumers.
//!
//! Provides lightweight manifest/text queries (scene discovery, flag scanning,
//! DSL directory discovery, map-object loading, and required-field validation)
//! over any [`ProjectFiles`] backend. (Full compiler/schema checks live in
//! `crate::check`.)

use std::collections::BTreeSet;

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::manifest::Manifest;
use crate::map::MapObjects;
use crate::project::{DEFAULT_MAPS_DIR, MANIFEST_FILE};
use crate::vfs::{join_path, ProjectFiles};

/// Summary of one `.scene` file discovered in a project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SceneSummary {
    /// Stable identifier: path minus `.scene`, collapsing a trailing `/script`.
    pub stem: String,
    /// Declared `game_scene` / `@storyline` names found in the file.
    pub names: Vec<String>,
    /// Project-relative POSIX path.
    pub path: String,
}

/// Return the canonical project-relative DSL directories for `manifest`.
pub fn discover_dsl_dirs(manifest: &Manifest) -> Vec<String> {
    manifest.dsl_dirs_rel()
}

/// Read and parse `.dotzuki-editor.json` from any [`ProjectFiles`] VFS.
pub fn load_manifest_from_vfs(files: &dyn ProjectFiles) -> Result<Manifest> {
    let bytes = files.read(MANIFEST_FILE)?;
    let manifest: Manifest = serde_json::from_slice(&bytes)?;
    Ok(manifest)
}

/// Discover all `.scene` files across the project's DSL directories.
pub fn list_scenes(files: &dyn ProjectFiles, manifest: &Manifest) -> Vec<SceneSummary> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for dir in discover_dsl_dirs(manifest) {
        for rel in files.list(&dir) {
            if !rel.ends_with(".scene") || !seen.insert(rel.clone()) {
                continue;
            }
            let text = files
                .read(&rel)
                .ok()
                .and_then(|b| String::from_utf8(b).ok())
                .unwrap_or_default();
            let stem = scene_stem_for(&dir, &rel);
            let names = extract_scene_names(&text);
            out.push(SceneSummary {
                stem,
                names,
                path: rel,
            });
        }
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

fn scene_stem_for(base_dir: &str, full_path: &str) -> String {
    let rel = if base_dir.is_empty() {
        full_path
    } else {
        full_path
            .strip_prefix(base_dir)
            .map(|s| s.trim_start_matches('/'))
            .unwrap_or(full_path)
    };
    let no_ext = rel.strip_suffix(".scene").unwrap_or(rel);
    no_ext.strip_suffix("/script").unwrap_or(no_ext).to_string()
}

fn extract_scene_names(text: &str) -> Vec<String> {
    let mut names = BTreeSet::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("game_scene") {
            if rest.starts_with(char::is_whitespace) {
                let ident: String = rest
                    .trim_start()
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .collect();
                if !ident.is_empty() {
                    names.insert(ident);
                }
            }
        } else if let Some(rest) = trimmed.strip_prefix("@storyline") {
            let trimmed_rest = rest.trim_start();
            if let Some(inner) = trimmed_rest.strip_prefix('(') {
                if let Some((q, _)) = parse_leading_quoted(inner.trim_start()) {
                    names.insert(q);
                }
            } else {
                let ident: String = trimmed_rest
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .collect();
                if !ident.is_empty() {
                    names.insert(ident);
                }
            }
        }
    }
    names.into_iter().collect()
}

/// Scan `.scene` and `.js` files across the project's DSL directories for
/// flag names passed to `getFlag`/`setFlag`/`hasFlag`/`flag`/`has_flag`.
pub fn scan_flags(files: &dyn ProjectFiles, manifest: &Manifest) -> Vec<String> {
    const CALL_NAMES: &[&str] = &["getFlag", "setFlag", "hasFlag", "has_flag", "flag"];
    let mut flags = BTreeSet::new();
    for dir in discover_dsl_dirs(manifest) {
        for rel in files.list(&dir) {
            if !(rel.ends_with(".scene") || rel.ends_with(".js")) {
                continue;
            }
            let Ok(bytes) = files.read(&rel) else {
                continue;
            };
            let Ok(text) = String::from_utf8(bytes) else {
                continue;
            };
            for &fn_name in CALL_NAMES {
                scan_fn_string_args(&text, fn_name, &mut flags);
            }
        }
    }
    flags.into_iter().collect()
}

fn scan_fn_string_args(text: &str, fn_name: &str, out: &mut BTreeSet<String>) {
    let mut offset = 0;
    while let Some(pos) = text[offset..].find(fn_name) {
        let abs = offset + pos;
        let prev_ok = abs == 0
            || !text.as_bytes()[abs - 1].is_ascii_alphanumeric()
                && text.as_bytes()[abs - 1] != b'_';
        let after = abs + fn_name.len();
        offset = after;
        if !prev_ok {
            continue;
        }
        let rest = text[after..].trim_start();
        let Some(inner) = rest.strip_prefix('(') else {
            continue;
        };
        if let Some((arg, _)) = parse_leading_quoted(inner.trim_start()) {
            if !arg.is_empty() {
                out.insert(arg);
            }
        }
    }
}

fn parse_leading_quoted(s: &str) -> Option<(String, usize)> {
    let quote = s.as_bytes().first()?;
    if *quote != b'"' && *quote != b'\'' {
        return None;
    }
    let q = *quote as char;
    let mut out = String::new();
    let mut chars = s[1..].char_indices();
    while let Some((idx, ch)) = chars.next() {
        if ch == '\\' {
            if let Some((_, next)) = chars.next() {
                out.push(next);
            }
            continue;
        }
        if ch == q {
            return Some((out, idx + 2));
        }
        out.push(ch);
    }
    None
}

/// Validate that `map_id` is a single safe relative path segment (rejecting
/// empty strings, `.`, `..`, separators, drive prefixes, and NUL bytes).
fn validate_map_id(map_id: &str) -> Result<()> {
    if map_id.is_empty()
        || map_id == "."
        || map_id == ".."
        || map_id.contains('/')
        || map_id.contains('\\')
        || map_id.contains(':')
        || map_id.contains('\0')
    {
        bail!("invalid map id: {map_id:?}");
    }
    Ok(())
}

/// Load a map's `objects.json` (or legacy sidecar) from any [`ProjectFiles`] VFS.
///
/// Delegates to [`MapObjects::load_with_files`]: returns an empty sidecar when
/// neither file exists, and propagates an error when a sidecar exists but fails
/// to read or parse.
pub fn list_map_objects(
    files: &dyn ProjectFiles,
    manifest: &Manifest,
    map_id: &str,
) -> Result<MapObjects> {
    validate_map_id(map_id)?;
    let data_root = join_path("", &manifest.data_root);
    let maps_dir = manifest
        .activities
        .iter()
        .find(|a| a.kind == "map")
        .and_then(|a| a.config.get("mapsDir").and_then(Value::as_str))
        .unwrap_or(DEFAULT_MAPS_DIR);
    let map_dir = join_path(&join_path(&data_root, maps_dir), map_id);
    MapObjects::load_with_files(files, &map_dir)
}

/// Validate that `record` is a JSON object containing every non-empty required field.
pub fn validate_record(record: &Value, required_fields: &[String]) -> Vec<String> {
    let Some(obj) = record.as_object() else {
        return vec!["record must be a JSON object".to_string()];
    };
    let mut errors = Vec::new();
    for field in required_fields {
        match obj.get(field) {
            None | Some(Value::Null) => {
                errors.push(format!("missing required field '{field}'"));
            }
            Some(Value::String(s)) if s.trim().is_empty() => {
                errors.push(format!("required field '{field}' must be non-empty"));
            }
            _ => {}
        }
    }
    errors
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vfs::MemoryFiles;
    use std::collections::HashMap;

    #[test]
    fn list_scenes_scan_flags_map_objects_and_validate_record_work_over_vfs() {
        let mut files = HashMap::new();
        files.insert(
            ".dotzuki-editor.json".into(),
            br#"{
  "name": "QueryDemo",
  "dataRoot": "./data",
  "activities": [
    { "id": "maps", "type": "map", "enabled": true, "config": { "mapsDir": "maps" } },
    { "id": "story", "type": "story", "enabled": true, "config": { "scenesDir": "maps" } }
  ]
}"#
            .to_vec(),
        );
        files.insert(
            "data/maps/Town/script.scene".into(),
            br#"game_scene Town {
  @storylines {
    @storyline("intro") {
      if getFlag("met_guide") {
        setFlag("opened_gate", true)
      }
    }
  }
}"#
            .to_vec(),
        );
        files.insert(
            "data/maps/Town/objects.json".into(),
            br#"{"npcs":[{"id":1,"name":"guide","x":3,"y":4}]}"#.to_vec(),
        );

        let vfs = MemoryFiles::new(files);
        let manifest = load_manifest_from_vfs(&vfs).unwrap();
        let scenes = list_scenes(&vfs, &manifest);
        assert_eq!(scenes.len(), 1);
        assert_eq!(scenes[0].stem, "Town");
        assert!(scenes[0].names.contains(&"Town".to_string()));
        assert!(scenes[0].names.contains(&"intro".to_string()));

        let flags = scan_flags(&vfs, &manifest);
        assert_eq!(flags, vec!["met_guide", "opened_gate"]);

        let objs = list_map_objects(&vfs, &manifest, "Town").unwrap();
        assert_eq!(objs.npcs.len(), 1);
        assert_eq!(objs.npcs[0].id, 1);
        assert_eq!(objs.npcs[0].name, "guide");

        assert!(list_map_objects(&vfs, &manifest, "../escape").is_err());
        assert!(list_map_objects(&vfs, &manifest, "a/b").is_err());

        let mut bad_files = HashMap::new();
        bad_files.insert(
            ".dotzuki-editor.json".into(),
            br#"{"name":"Bad","dataRoot":"./data","activities":[]}"#.to_vec(),
        );
        bad_files.insert(
            "data/maps/Broken/objects.json".into(),
            b"{not json".to_vec(),
        );
        let bad_vfs = MemoryFiles::new(bad_files);
        let bad_manifest = load_manifest_from_vfs(&bad_vfs).unwrap();
        assert!(
            list_map_objects(&bad_vfs, &bad_manifest, "Broken").is_err(),
            "corrupt sidecar must return Err instead of empty default"
        );

        let errs = validate_record(
            &serde_json::json!({"id": "aria", "name": ""}),
            &["id".into(), "name".into()],
        );
        assert_eq!(errs.len(), 1);
        assert!(errs[0].contains("name"));
    }
}
