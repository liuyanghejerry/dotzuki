//! VFS-backed project integrity checker (`dotzuki check` / `dotzuki mcp` / WASM).
//!
//! Compiles every DSL file in a zero-Rust game project in memory, validates
//! battle rules, data-table records & schemas, foreign keys, map warps /
//! collision / encounters / sprites, audio tracks, and `.scene` AST
//! cross-references against any [`ProjectFiles`] backend (`DiskFiles` on
//! native CLI/MCP, `MemoryFiles` in WASM/editor memory).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use dotzuki_engine_dsl::ast::{Expression, GameScene, SourceSpan, StoryStmt};
use dotzuki_engine_dsl::compiler::{compile_files_with_scene_asts, CompileReport, DSL_EXTENSIONS};
use serde::Serialize;

use crate::audio::{classify_audio_asset_path, parse_chiptune_track_id, AudioAssetKind};
use crate::battle::parse_learnset_entries;
use crate::game::walk_sheet_candidates;
use crate::manifest::{Manifest, TableDef, DEFAULT_RULES_FILE};
use crate::map::{MapObjects, LEGACY_SIDECAR, OBJECTS_SIDECAR};
use crate::project::{DEFAULT_MAPS_DIR, MANIFEST_FILE};
#[cfg(not(target_arch = "wasm32"))]
use crate::vfs::DiskFiles;
use crate::vfs::{join_path, ProjectFiles};
use crate::{parse_tmx, validate_ruleset, PngTileset};

/// Normalize a project-relative path into canonical forward-slash POSIX form,
/// resolving `.` and internal `..` segments lexically and returning `None`
/// when empty, absolute, or escaping above the project root.
pub fn normalize_rel_posix(raw: &str) -> Option<String> {
    let clean = raw.trim().replace('\\', "/");
    if clean.is_empty() || clean.starts_with('/') || clean.as_bytes().get(1) == Some(&b':') {
        return None;
    }
    let mut parts: Vec<&str> = Vec::new();
    for seg in clean.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other),
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("/"))
    }
}

/// Extract a valid DSL extension (`scene`, `gui`, `theme`, `style`) from
/// `full_path` inside `base_dir`, filtering hidden/excluded subdirectories
/// strictly relative to `base_dir` and requiring an actual `.ext` suffix on
/// the filename.
pub(crate) fn dsl_extension_in_dir<'a>(base_dir: &str, full_path: &'a str) -> Option<&'a str> {
    let rel_inside = if base_dir.is_empty() {
        full_path
    } else {
        full_path
            .strip_prefix(base_dir)
            .map(|r| r.trim_start_matches('/'))
            .unwrap_or(full_path)
    };
    if rel_inside
        .split('/')
        .any(|c| c.starts_with('.') || c == "node_modules" || c == "target")
    {
        return None;
    }
    let filename = rel_inside.rsplit('/').next().unwrap_or(rel_inside);
    let (stem, ext) = filename.rsplit_once('.')?;
    if stem.is_empty() || !DSL_EXTENSIONS.contains(&ext) {
        return None;
    }
    Some(ext)
}

/// A project's full diagnostic picture: the parsed manifest, the DSL dirs that
/// were compiled, the compile report, battle-section diagnostics, deep data
/// record & foreign-key diagnostics, map integrity diagnostics, `.scene` AST
/// cross-reference diagnostics, and advisory warnings.
pub struct ProjectDiagnostics {
    pub manifest: Manifest,
    pub dsl_dirs: Vec<PathBuf>,
    pub report: CompileReport,
    pub battle_diags: Vec<String>,
    pub data_diags: Vec<String>,
    pub map_diags: Vec<String>,
    pub scene_diags: Vec<String>,
    pub warnings: Vec<String>,
}

/// JSON-serializable summary of [`ProjectDiagnostics`].
#[derive(Debug, Clone, Serialize)]
pub struct DiagnosticsJson {
    pub ok: bool,
    pub project_name: String,
    pub total_errors: usize,
    pub total_warnings: usize,
    pub dsl_diagnostics: Vec<String>,
    pub battle_diagnostics: Vec<String>,
    pub data_diagnostics: Vec<String>,
    pub map_diagnostics: Vec<String>,
    pub scene_diagnostics: Vec<String>,
    pub warnings: Vec<String>,
}

impl ProjectDiagnostics {
    /// Total blocking error count across all check passes.
    pub fn total(&self) -> usize {
        self.report.diagnostics.len()
            + self.battle_diags.len()
            + self.data_diags.len()
            + self.map_diags.len()
            + self.scene_diags.len()
    }

    /// Every blocking diagnostic message across all passes.
    pub fn all(&self) -> impl Iterator<Item = &String> {
        self.report
            .diagnostics
            .iter()
            .chain(self.battle_diags.iter())
            .chain(self.data_diags.iter())
            .chain(self.map_diags.iter())
            .chain(self.scene_diags.iter())
    }

    /// Convert to a structured JSON summary (used by `--json`, `dotzuki mcp`, and WASM).
    pub fn to_json_summary(&self) -> DiagnosticsJson {
        DiagnosticsJson {
            ok: self.total() == 0,
            project_name: self.manifest.name.clone(),
            total_errors: self.total(),
            total_warnings: self.warnings.len(),
            dsl_diagnostics: self.report.diagnostics.clone(),
            battle_diagnostics: self.battle_diags.clone(),
            data_diagnostics: self.data_diags.clone(),
            map_diagnostics: self.map_diags.clone(),
            scene_diagnostics: self.scene_diags.clone(),
            warnings: self.warnings.clone(),
        }
    }
}

fn vfs_display_path(files: &dyn ProjectFiles, rel: &str) -> PathBuf {
    match files.root() {
        Some(root) if rel.is_empty() => root.to_path_buf(),
        Some(root) => root.join(rel),
        None if rel.is_empty() => PathBuf::from("<memory>"),
        None => PathBuf::from(rel),
    }
}

fn vfs_dir_exists(files: &dyn ProjectFiles, rel_dir: &str) -> bool {
    if let Some(root) = files.root() {
        let dir = if rel_dir.is_empty() {
            root.to_path_buf()
        } else {
            root.join(rel_dir)
        };
        dir.is_dir()
    } else {
        !files.list(rel_dir).is_empty()
    }
}

/// Diagnose a project backed by any [`ProjectFiles`] VFS (`DiskFiles`, `MemoryFiles`, `PackFiles`).
pub fn diagnose_files(files: &dyn ProjectFiles, strict: bool) -> Result<ProjectDiagnostics> {
    if !files.exists(MANIFEST_FILE) {
        let root_disp = vfs_display_path(files, "");
        bail!(
            "No {MANIFEST_FILE} found in {} — not a jrpg game project",
            root_disp.display()
        );
    }
    let manifest_disp = vfs_display_path(files, MANIFEST_FILE);
    let bytes = files
        .read_bytes(MANIFEST_FILE)
        .with_context(|| format!("failed to read {}", manifest_disp.display()))?;
    let text = std::str::from_utf8(&bytes)
        .with_context(|| format!("{} is not UTF-8", manifest_disp.display()))?;
    let manifest: Manifest = serde_json::from_str(text)
        .with_context(|| format!("failed to parse {}", manifest_disp.display()))?;

    let dsl_dirs = match files.root() {
        Some(root) => manifest.dsl_dirs(root),
        None => manifest
            .dsl_dirs_rel()
            .into_iter()
            .map(PathBuf::from)
            .collect(),
    };

    let (mut report, scene_asts) = compile_vfs_capturing_asts(files, &manifest);
    validate_manifest_theme(&manifest, &mut report);
    let battle_diags = battle_diagnostics_files(&manifest, files);

    let mut data_diags = Vec::new();
    let mut map_diags = Vec::new();
    let mut scene_diags = Vec::new();
    let mut warnings = Vec::new();

    let table_index =
        validate_data_records_and_fks(&manifest, files, strict, &mut data_diags, &mut warnings);
    let map_index = validate_maps(
        &manifest,
        files,
        &table_index,
        strict,
        &mut map_diags,
        &mut warnings,
    );
    validate_scene_references(
        &manifest,
        files,
        &scene_asts,
        &table_index,
        &map_index,
        strict,
        &mut scene_diags,
        &mut warnings,
    );

    if strict && !warnings.is_empty() {
        scene_diags.append(&mut warnings);
    }

    Ok(ProjectDiagnostics {
        manifest,
        dsl_dirs,
        report,
        battle_diags,
        data_diags,
        map_diags,
        scene_diags,
        warnings,
    })
}

/// Load the on-disk project manifest and compute all diagnostics without printing.
#[cfg(not(target_arch = "wasm32"))]
pub fn diagnose(dir: &Path) -> Result<ProjectDiagnostics> {
    diagnose_with_options(dir, false)
}

/// Load the on-disk project manifest and compute all diagnostics with `strict` mode control.
#[cfg(not(target_arch = "wasm32"))]
pub fn diagnose_with_options(dir: &Path, strict: bool) -> Result<ProjectDiagnostics> {
    let disk = DiskFiles::new(dir);
    diagnose_files(&disk, strict)
}

/// Convert an on-disk DSL path under `project_root` into a project-relative
/// forward-slash POSIX path so `@import "..."` traversal boundaries match
/// `LoadedProject::compile_project_dsl`.
#[cfg(not(target_arch = "wasm32"))]
pub fn to_project_rel_posix(
    project_root: &Path,
    canon_root: Option<&Path>,
    raw_path: &Path,
) -> String {
    if let Ok(rel) = raw_path.strip_prefix(project_root) {
        let joined = rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/");
        if let Some(norm) = normalize_rel_posix(&joined) {
            return norm;
        }
    }
    if let Some(croot) = canon_root {
        let resolved = std::fs::canonicalize(raw_path).or_else(|_| {
            let parent = raw_path.parent().context("no parent")?;
            let fname = raw_path.file_name().context("no file_name")?;
            Ok::<PathBuf, anyhow::Error>(std::fs::canonicalize(parent)?.join(fname))
        });
        if let Ok(cpath) = resolved {
            if let Ok(rel) = cpath.strip_prefix(croot) {
                let joined = rel
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join("/");
                if let Some(norm) = normalize_rel_posix(&joined) {
                    return norm;
                }
            }
        }
    }
    let fallback = raw_path
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/");
    normalize_rel_posix(&fallback).unwrap_or(fallback)
}

fn validate_manifest_theme(manifest: &Manifest, report: &mut CompileReport) {
    let Some(requested) = manifest
        .game
        .as_ref()
        .and_then(|g| g.theme.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return;
    };
    let mut available: Vec<String> = Vec::new();
    for (_, json, _) in &report.themes {
        for (name, _) in
            dotzuki_renderer::layout_engine::theme_tokens::parse_compiled_theme_json(json)
        {
            if !available.iter().any(|n| n == &name) {
                available.push(name);
            }
        }
    }
    let matched = available
        .iter()
        .any(|n| n == requested || n.eq_ignore_ascii_case(requested));
    if !matched {
        let avail_note = if available.is_empty() {
            "project compiled no @theme blocks".to_string()
        } else {
            available.sort();
            format!("available @theme names: {}", available.join(", "))
        };
        report.diagnostics.push(format!(
            "{MANIFEST_FILE}: game.theme '{requested}' does not match any compiled @theme ({avail_note})"
        ));
    }
}

/// Compile DSL directories through [`ProjectFiles`] while capturing parsed [`GameScene`] ASTs.
fn compile_vfs_capturing_asts(
    files: &dyn ProjectFiles,
    manifest: &Manifest,
) -> (CompileReport, Vec<GameScene>) {
    let mut raw_files: Vec<(String, String, String)> = Vec::new();
    let mut read_errs: Vec<String> = Vec::new();
    let mut seen_paths = HashSet::new();

    for dir in manifest.dsl_dirs_rel() {
        let norm_dir = normalize_rel_posix(&dir).unwrap_or_default();
        for raw_path in files.list(&dir) {
            let Some(path) = normalize_rel_posix(&raw_path) else {
                continue;
            };
            let Some(ext) = dsl_extension_in_dir(&norm_dir, &path) else {
                continue;
            };
            let ext = ext.to_string();
            if !seen_paths.insert(path.clone()) {
                continue;
            }
            match files.read_bytes(&raw_path) {
                Ok(bytes) => match std::str::from_utf8(&bytes) {
                    Ok(content) => raw_files.push((ext, path, content.to_string())),
                    Err(_) => read_errs.push(format!("Failed to read {path}: not UTF-8")),
                },
                Err(e) => read_errs.push(format!("Failed to read {path}: {e:#}")),
            }
        }
    }

    if raw_files.is_empty() && read_errs.is_empty() {
        return (CompileReport::default(), Vec::new());
    }
    let mut scenes = Vec::new();
    let mut report = compile_files_with_scene_asts(&raw_files, None, |scene| {
        scenes.push(scene.clone());
    });
    report.diagnostics.extend(read_errs);
    (report, scenes)
}

// ── Rich schema + record validation & foreign keys ──────────────────────────

#[derive(Debug, Clone)]
pub struct RichFieldSchema {
    pub key: String,
    pub field_type: Option<String>,
    pub required: bool,
    pub options: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct RichTableSchema {
    pub id: String,
    pub dir: String,
    pub id_field: String,
    pub fields: Vec<RichFieldSchema>,
}

/// Extract rich field metadata (`type`, `required`, `options`) from the
/// manifest's `data` activity tables.
pub fn extract_rich_tables(manifest: &Manifest) -> Vec<RichTableSchema> {
    let mut out = Vec::new();
    for activity in &manifest.activities {
        if activity.kind != "data" {
            continue;
        }
        let Some(tables) = activity.config.get("tables").and_then(|v| v.as_array()) else {
            continue;
        };
        for table in tables {
            let (Some(id), Some(dir)) = (
                table.get("id").and_then(|v| v.as_str()),
                table.get("dir").and_then(|v| v.as_str()),
            ) else {
                continue;
            };
            let id_field = table
                .get("idField")
                .and_then(|v| v.as_str())
                .unwrap_or("id")
                .to_string();
            let mut fields = Vec::new();
            if let Some(arr) = table.get("fields").and_then(|v| v.as_array()) {
                for f in arr {
                    if let Some(s) = f.as_str() {
                        fields.push(RichFieldSchema {
                            key: s.to_string(),
                            field_type: None,
                            required: false,
                            options: Vec::new(),
                        });
                    } else if let Some(obj) = f.as_object() {
                        let Some(key) = obj
                            .get("key")
                            .or_else(|| obj.get("id"))
                            .and_then(|v| v.as_str())
                        else {
                            continue;
                        };
                        let field_type = obj
                            .get("type")
                            .and_then(|v| v.as_str())
                            .map(|s| s.to_ascii_lowercase());
                        let required = obj
                            .get("required")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false);
                        let options = obj
                            .get("options")
                            .and_then(|v| v.as_array())
                            .map(|opts| {
                                opts.iter()
                                    .filter_map(|o| o.as_str().map(str::to_string))
                                    .collect()
                            })
                            .unwrap_or_default();
                        fields.push(RichFieldSchema {
                            key: key.to_string(),
                            field_type,
                            required,
                            options,
                        });
                    }
                }
            }
            out.push(RichTableSchema {
                id: id.to_string(),
                dir: dir.to_string(),
                id_field,
                fields,
            });
        }
    }
    out
}

/// Validate one JSON record against a [`RichTableSchema`], pushing schema
/// violations into `errors` and option mismatches into `warnings`.
pub fn validate_record_value(
    schema: &RichTableSchema,
    record_label: &str,
    val: &serde_json::Value,
    errors: &mut Vec<String>,
    warnings: &mut Vec<String>,
) {
    let Some(obj) = val.as_object() else {
        errors.push(format!(
            "data table '{}' record {}: expected JSON object",
            schema.id, record_label
        ));
        return;
    };

    for field in &schema.fields {
        let is_id_field = field.key == schema.id_field;
        match obj.get(&field.key) {
            None => {
                if field.required && !is_id_field {
                    errors.push(format!(
                        "data table '{}' record {}: missing required field '{}'",
                        schema.id, record_label, field.key
                    ));
                }
            }
            Some(serde_json::Value::Null) => {
                if field.required || is_id_field {
                    errors.push(format!(
                        "data table '{}' record {}: required field '{}' cannot be null",
                        schema.id, record_label, field.key
                    ));
                }
            }
            Some(v) => {
                if let Some(ft) = field.field_type.as_deref() {
                    let type_ok = match ft {
                        "string" => v.is_string(),
                        "int" | "integer" => is_integral_json_number(v),
                        "number" | "float" => v.is_number(),
                        "boolean" | "bool" => v.is_boolean(),
                        "array" | "list" | "multiselect" => v.is_array(),
                        "object" => v.is_object(),
                        "select" => v.is_string(),
                        _ => true,
                    };
                    if !type_ok {
                        let got = if matches!(ft, "int" | "integer") && v.is_number() {
                            "fractional number"
                        } else {
                            json_type_name(v)
                        };
                        errors.push(format!(
                            "data table '{}' record {}: field '{}' expected type '{}', got {}",
                            schema.id, record_label, field.key, ft, got
                        ));
                    } else if ft == "select" && !field.options.is_empty() {
                        if let Some(s) = v.as_str() {
                            if !s.is_empty() && !field.options.iter().any(|o| o == s) {
                                warnings.push(format!(
                                    "data table '{}' record {}: field '{}' value '{}' is not in declared options {:?}",
                                    schema.id, record_label, field.key, s, field.options
                                ));
                            }
                        }
                    }
                }
            }
        }
    }
}

fn is_integral_json_number(v: &serde_json::Value) -> bool {
    let Some(n) = v.as_number() else {
        return false;
    };
    if n.is_i64() || n.is_u64() {
        return true;
    }
    n.as_f64()
        .is_some_and(|f| f.is_finite() && f.fract() == 0.0)
}

fn json_type_name(v: &serde_json::Value) -> &'static str {
    match v {
        serde_json::Value::Null => "null",
        serde_json::Value::Bool(_) => "boolean",
        serde_json::Value::Number(_) => "number",
        serde_json::Value::String(_) => "string",
        serde_json::Value::Array(_) => "array",
        serde_json::Value::Object(_) => "object",
    }
}

#[derive(Default)]
struct LoadedTableIndex {
    /// `table_id` → whether its directory exists.
    dir_exists: HashMap<String, bool>,
    /// `table_id` → `(record_id → (display_path, json_value))`.
    records: HashMap<String, BTreeMap<String, (PathBuf, serde_json::Value)>>,
}

impl LoadedTableIndex {
    fn has_dir(&self, table_id: &str) -> bool {
        self.dir_exists.get(table_id).copied().unwrap_or(false)
    }

    fn has_records(&self, table_id: &str) -> bool {
        self.records.get(table_id).is_some_and(|m| !m.is_empty())
    }

    fn contains(&self, table_id: &str, record_id: &str) -> bool {
        self.records
            .get(table_id)
            .is_some_and(|m| m.contains_key(record_id))
    }
}

fn direct_child_name<'a>(dir_rel: &str, path: &'a str) -> Option<&'a str> {
    let rest = if dir_rel.is_empty() {
        path
    } else {
        path.strip_prefix(dir_rel)?.strip_prefix('/')?
    };
    if rest.is_empty() || rest.contains('/') {
        None
    } else {
        Some(rest)
    }
}

fn validate_data_records_and_fks(
    manifest: &Manifest,
    files: &dyn ProjectFiles,
    strict: bool,
    diags: &mut Vec<String>,
    warnings: &mut Vec<String>,
) -> LoadedTableIndex {
    let mut index = LoadedTableIndex::default();
    let schemas = extract_rich_tables(manifest);

    for schema in &schemas {
        if index.dir_exists.contains_key(&schema.id) {
            continue;
        }
        let dir_rel = join_path(&manifest.data_root, &schema.dir);
        let exists = vfs_dir_exists(files, &dir_rel);
        index.dir_exists.insert(schema.id.clone(), exists);
        let mut table_map = BTreeMap::new();
        if exists {
            for rel_path in files.list(&dir_rel) {
                let Some(file_name) = direct_child_name(&dir_rel, &rel_path) else {
                    continue;
                };
                let Some(stem) = file_name.strip_suffix(".json") else {
                    continue;
                };
                let stem = stem.to_string();
                let disp_path = vfs_display_path(files, &rel_path);
                let bytes = match files.read_bytes(&rel_path) {
                    Ok(b) => b,
                    Err(e) => {
                        diags.push(format!("failed to read {}: {e}", disp_path.display()));
                        continue;
                    }
                };
                let text = match std::str::from_utf8(&bytes) {
                    Ok(t) => t,
                    Err(e) => {
                        diags.push(format!("failed to read {}: {e}", disp_path.display()));
                        continue;
                    }
                };
                let val: serde_json::Value = match serde_json::from_str(text) {
                    Ok(v) => v,
                    Err(e) => {
                        diags.push(format!("invalid JSON in {}: {e}", disp_path.display()));
                        continue;
                    }
                };
                validate_record_value(
                    schema,
                    &format!("'{}' ({})", stem, disp_path.display()),
                    &val,
                    diags,
                    warnings,
                );
                let rec_id = val
                    .get(&schema.id_field)
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&stem)
                    .to_string();
                if rec_id != stem {
                    warnings.push(format!(
                        "data table '{}' record {}: '{}' field is '{}' but filename stem is '{}' (runtime looks up by filename stem)",
                        schema.id,
                        disp_path.display(),
                        schema.id_field,
                        rec_id,
                        stem
                    ));
                }
                table_map.insert(stem, (disp_path, val));
            }
        }
        index.records.insert(schema.id.clone(), table_map);
    }

    let Some(battle) = &manifest.battle else {
        return index;
    };

    let party_table = battle.party.as_ref().map(|r| r.table.as_str());
    let enemies_table = battle.enemies.as_ref().map(|r| r.table.as_str());
    let skills_table = battle.skills.as_ref().map(|s| s.table.as_str());
    let items_table = battle.items.as_ref().map(|i| i.table.as_str());
    let encounters_table = battle.encounters.as_ref().map(|e| e.table.as_str());
    let skills_field = battle
        .skills
        .as_ref()
        .map(|s| s.field.as_str())
        .unwrap_or(crate::manifest::DEFAULT_SKILLS_FIELD);

    // 1. Encounters -> enemies foreign key.
    if let (Some(enc_t), Some(enemy_t)) = (encounters_table, enemies_table) {
        if index.has_dir(enemy_t) || strict {
            if let Some(enc_records) = index.records.get(enc_t) {
                for (enc_id, (path, val)) in enc_records {
                    match val.get("enemies").and_then(|v| v.as_array()) {
                        Some(arr) if !arr.is_empty() => {
                            for entry in arr {
                                match entry.as_str() {
                                    Some(enemy_id) => {
                                        if !index.contains(enemy_t, enemy_id) {
                                            diags.push(format!(
                                                "encounter '{}' ({}) references nonexistent enemy id '{}' in table '{}'",
                                                enc_id,
                                                path.display(),
                                                enemy_id,
                                                enemy_t
                                            ));
                                        }
                                    }
                                    None => diags.push(format!(
                                        "encounter '{}' ({}): 'enemies' entries must be string ids",
                                        enc_id,
                                        path.display()
                                    )),
                                }
                            }
                        }
                        _ => diags.push(format!(
                            "encounter '{}' ({}) must have a non-empty 'enemies' array",
                            enc_id,
                            path.display()
                        )),
                    }
                }
            }
        }
    }

    // 2. Combatants (party & enemies) -> starting skills & learnset foreign keys.
    if let Some(skill_t) = skills_table {
        if index.has_dir(skill_t) || strict {
            for combatant_t in [party_table, enemies_table].into_iter().flatten() {
                if let Some(recs) = index.records.get(combatant_t) {
                    for (cid, (path, val)) in recs {
                        if let Some(arr) = val.get(skills_field).and_then(|v| v.as_array()) {
                            for item in arr {
                                match item.as_str() {
                                    Some(skill_id) => {
                                        if !index.contains(skill_t, skill_id) {
                                            diags.push(format!(
                                                "{} record '{}' ({}) references nonexistent skill id '{}' in table '{}'",
                                                combatant_t,
                                                cid,
                                                path.display(),
                                                skill_id,
                                                skill_t
                                            ));
                                        }
                                    }
                                    None => diags.push(format!(
                                        "{} record '{}' ({}): '{}' entries must be string ids",
                                        combatant_t,
                                        cid,
                                        path.display(),
                                        skills_field
                                    )),
                                }
                            }
                        }

                        if let Some(ls) = val.get("learnset") {
                            validate_combatant_learnset_structure(
                                combatant_t,
                                cid,
                                path,
                                ls,
                                diags,
                            );
                            for (req_lv, skill_id) in parse_learnset_entries(val) {
                                if !index.contains(skill_t, &skill_id) {
                                    diags.push(format!(
                                        "{} record '{}' ({}) learnset (level {}) references nonexistent skill id '{}' in table '{}'",
                                        combatant_t,
                                        cid,
                                        path.display(),
                                        req_lv,
                                        skill_id,
                                        skill_t
                                    ));
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    // 3. `battle.party.starting` -> party table foreign key.
    if let Some(party_ref) = &battle.party {
        if let Some(starting) = &party_ref.starting {
            if index.has_dir(&party_ref.table) || strict {
                for member_id in starting {
                    if !index.contains(&party_ref.table, member_id) {
                        diags.push(format!(
                            "battle.party.starting references nonexistent record '{}' in party table '{}'",
                            member_id, party_ref.table
                        ));
                    }
                }
            }
        }
    }

    // 4. `battle.items.starting` -> items table foreign key.
    if let (Some(items_cfg), Some(item_t)) = (&battle.items, items_table) {
        if index.has_dir(item_t) || strict {
            let mut keys: Vec<&String> = items_cfg.starting.keys().collect();
            keys.sort();
            for item_id in keys {
                if !index.contains(item_t, item_id) {
                    diags.push(format!(
                        "battle.items.starting references nonexistent item '{}' in items table '{}'",
                        item_id, item_t
                    ));
                }
            }
        }
    }

    index
}

fn validate_combatant_learnset_structure(
    combatant_t: &str,
    cid: &str,
    path: &Path,
    ls: &serde_json::Value,
    diags: &mut Vec<String>,
) {
    match ls {
        serde_json::Value::Null => {}
        serde_json::Value::Array(arr) => {
            for entry in arr {
                let Some(obj) = entry.as_object() else {
                    diags.push(format!(
                        "{} record '{}' ({}): 'learnset' array entries must be objects",
                        combatant_t,
                        cid,
                        path.display()
                    ));
                    continue;
                };
                if !obj
                    .get("level")
                    .and_then(|v| v.as_u64())
                    .is_some_and(|lv| lv >= 1)
                {
                    diags.push(format!(
                        "{} record '{}' ({}): 'learnset' entry must have a positive integer 'level'",
                        combatant_t,
                        cid,
                        path.display()
                    ));
                }
                if let Some(sk) = obj.get("skill") {
                    if sk.as_str().map(str::trim).unwrap_or("").is_empty() {
                        diags.push(format!(
                            "{} record '{}' ({}): 'learnset' entry 'skill' must be a non-empty string id",
                            combatant_t,
                            cid,
                            path.display()
                        ));
                    }
                }
                if let Some(sks) = obj.get("skills") {
                    match sks.as_array() {
                        Some(list) => {
                            if list
                                .iter()
                                .any(|v| v.as_str().map(str::trim).unwrap_or("").is_empty())
                            {
                                diags.push(format!(
                                    "{} record '{}' ({}): 'learnset' entry 'skills' must contain non-empty string ids",
                                    combatant_t,
                                    cid,
                                    path.display()
                                ));
                            }
                        }
                        None => diags.push(format!(
                            "{} record '{}' ({}): 'learnset' entry 'skills' must be an array of string ids",
                            combatant_t,
                            cid,
                            path.display()
                        )),
                    }
                }
                if !obj.contains_key("skill") && !obj.contains_key("skills") {
                    diags.push(format!(
                        "{} record '{}' ({}): 'learnset' entry must define 'skill' or 'skills'",
                        combatant_t,
                        cid,
                        path.display()
                    ));
                }
            }
        }
        serde_json::Value::Object(map) => {
            for (k, v) in map {
                if k.trim().parse::<u32>().map_or(true, |lv| lv == 0) {
                    diags.push(format!(
                        "{} record '{}' ({}): 'learnset' key '{}' must be a positive integer level",
                        combatant_t,
                        cid,
                        path.display(),
                        k
                    ));
                }
                let valid_val = match v {
                    serde_json::Value::String(s) => !s.trim().is_empty(),
                    serde_json::Value::Array(list) => {
                        !list.is_empty()
                            && list
                                .iter()
                                .all(|x| !x.as_str().map(str::trim).unwrap_or("").is_empty())
                    }
                    _ => false,
                };
                if !valid_val {
                    diags.push(format!(
                        "{} record '{}' ({}): 'learnset' value for level '{}' must be a non-empty skill id or array of skill ids",
                        combatant_t,
                        cid,
                        path.display(),
                        k
                    ));
                }
            }
        }
        _ => diags.push(format!(
            "{} record '{}' ({}): 'learnset' must be an array or object",
            combatant_t,
            cid,
            path.display()
        )),
    }
}

// ── Map integrity checks (warps, bounds, collision, encounters, sprites) ────

const MAX_CHECK_MAP_CELLS: usize = 1_048_576;

struct ParsedMapSummary {
    width: i32,
    height: i32,
    collision_l0: Vec<bool>,
    objects: MapObjects,
    objects_path: Option<PathBuf>,
}

impl ParsedMapSummary {
    fn in_bounds(&self, x: i32, y: i32) -> bool {
        x >= 0 && y >= 0 && x < self.width && y < self.height
    }

    fn is_blocked(&self, x: i32, y: i32) -> bool {
        if !self.in_bounds(x, y) {
            return true;
        }
        let idx = (y as usize) * (self.width as usize) + (x as usize);
        self.collision_l0.get(idx).copied().unwrap_or(false)
    }
}

fn maps_dir_rel(manifest: &Manifest) -> String {
    let maps_sub = manifest
        .activities
        .iter()
        .find(|a| a.kind == "map")
        .and_then(|a| a.config.get("mapsDir"))
        .and_then(|v| v.as_str())
        .unwrap_or(DEFAULT_MAPS_DIR);
    join_path(&manifest.data_root, maps_sub)
}

fn gfx_dir_rel(manifest: &Manifest) -> String {
    let gfx = manifest.gfx_root.as_deref().unwrap_or("gfx");
    join_path("", gfx)
}

fn discover_map_ids(files: &dyn ProjectFiles, maps_rel: &str) -> BTreeSet<String> {
    let mut ids = BTreeSet::new();
    for path in files.list(maps_rel) {
        let rest = if maps_rel.is_empty() {
            Some(path.as_str())
        } else {
            path.strip_prefix(maps_rel)
                .and_then(|s| s.strip_prefix('/'))
        };
        let Some(rest) = rest else { continue };
        if let Some((map_id, _tail)) = rest.split_once('/') {
            if !map_id.is_empty() {
                ids.insert(map_id.to_string());
            }
        }
    }
    ids
}

fn validate_maps(
    manifest: &Manifest,
    files: &dyn ProjectFiles,
    tables: &LoadedTableIndex,
    strict: bool,
    diags: &mut Vec<String>,
    _warnings: &mut Vec<String>,
) -> BTreeMap<String, ParsedMapSummary> {
    let mut maps = BTreeMap::new();
    let maps_rel = maps_dir_rel(manifest);
    let maps_disp = vfs_display_path(files, &maps_rel);
    let entry_map = manifest.game.as_ref().and_then(|g| g.entry_map.as_deref());
    if !vfs_dir_exists(files, &maps_rel) {
        if let Some(entry) = entry_map {
            diags.push(format!(
                "game.entryMap '{}' does not match any map with map.tmx.json under {}",
                entry,
                maps_disp.display()
            ));
        }
        return maps;
    }

    for map_id in discover_map_ids(files, &maps_rel) {
        let map_dir_rel = join_path(&maps_rel, &map_id);
        let tmx_rel = join_path(&map_dir_rel, "map.tmx.json");
        if !files.exists(&tmx_rel) {
            continue;
        }
        let tmx_disp = vfs_display_path(files, &tmx_rel);
        let tmx_bytes = match files.read_bytes(&tmx_rel) {
            Ok(b) => b,
            Err(e) => {
                diags.push(format!(
                    "map '{}': failed to read {}: {e}",
                    map_id,
                    tmx_disp.display()
                ));
                continue;
            }
        };
        let tmx_text = match std::str::from_utf8(&tmx_bytes) {
            Ok(t) => t,
            Err(e) => {
                diags.push(format!(
                    "map '{}': failed to read {}: {e}",
                    map_id,
                    tmx_disp.display()
                ));
                continue;
            }
        };
        let tmx = match parse_tmx(tmx_text) {
            Ok(t) => t,
            Err(e) => {
                diags.push(format!(
                    "map '{}': invalid TMX schema in {}: {e}",
                    map_id,
                    tmx_disp.display()
                ));
                continue;
            }
        };

        let checked_cells = (tmx.width > 0
            && tmx.height > 0
            && tmx.width <= u16::MAX as u32
            && tmx.height <= u16::MAX as u32)
            .then(|| (tmx.width as usize).checked_mul(tmx.height as usize))
            .flatten()
            .filter(|&c| c <= MAX_CHECK_MAP_CELLS);
        let Some(cells) = checked_cells else {
            diags.push(format!(
                "map '{}' ({}): invalid or oversized dimensions {}x{} (max {} cells)",
                map_id,
                tmx_disp.display(),
                tmx.width,
                tmx.height,
                MAX_CHECK_MAP_CELLS
            ));
            continue;
        };
        let width = tmx.width as i32;
        let height = tmx.height as i32;
        let tile_w = tmx.tile_width;
        let tile_h = tmx.tile_height;
        if tile_w == 0 || tile_h == 0 {
            diags.push(format!(
                "map '{}' ({}): invalid or missing tilewidth/tileheight ({}x{})",
                map_id,
                tmx_disp.display(),
                tile_w,
                tile_h
            ));
        } else if tile_w != tile_h {
            diags.push(format!(
                "map '{}' ({}): non-square tile dimensions ({}x{}); runtime renderer requires tilewidth == tileheight",
                map_id,
                tmx_disp.display(),
                tile_w,
                tile_h
            ));
        }

        let tileset_rel = join_path(&map_dir_rel, "tileset.png");
        let tileset_disp = vfs_display_path(files, &tileset_rel);
        if !files.exists(&tileset_rel) {
            diags.push(format!(
                "map '{}': missing required tileset {}",
                map_id,
                tileset_disp.display()
            ));
        } else if tile_w > 0 && tile_h > 0 {
            match files.read_bytes(&tileset_rel) {
                Ok(png_bytes) => {
                    if let Err(e) = PngTileset::from_png_bytes(&png_bytes, tile_w, tile_h) {
                        diags.push(format!(
                            "map '{}' ({}): invalid tileset.png: {e:#}",
                            map_id,
                            tileset_disp.display()
                        ));
                    }
                }
                Err(e) => {
                    diags.push(format!(
                        "map '{}' ({}): failed to read tileset.png: {e}",
                        map_id,
                        tileset_disp.display()
                    ));
                }
            }
        }

        let mut collision_l0 = Vec::new();
        for layer in &tmx.layers {
            let lname = layer.name.as_str();
            if layer.width != tmx.width || layer.height != tmx.height || layer.data.len() != cells {
                diags.push(format!(
                    "map '{}' layer '{}': expected {}x{} ({} cells), got {}x{} ({} cells)",
                    map_id,
                    lname,
                    tmx.width,
                    tmx.height,
                    cells,
                    layer.width,
                    layer.height,
                    layer.data.len()
                ));
            }
            if lname == "collision" {
                let take_len = layer.data.len().min(cells);
                collision_l0.clear();
                collision_l0.extend(layer.data.iter().take(take_len).map(|&gid| gid != 0));
            }
        }

        let sidecar_rel = [OBJECTS_SIDECAR, LEGACY_SIDECAR]
            .into_iter()
            .map(|name| join_path(&map_dir_rel, name))
            .find(|rel| files.exists(rel));
        let mut sidecar_disp = None;
        let objects = if let Some(ref sp_rel) = sidecar_rel {
            let disp = vfs_display_path(files, sp_rel);
            let parsed = files.read_bytes(sp_rel).and_then(|b| {
                let t = std::str::from_utf8(&b)?;
                Ok(serde_json::from_str::<MapObjects>(t)?)
            });
            sidecar_disp = Some(disp.clone());
            match parsed {
                Ok(obj) => obj,
                Err(e) => {
                    diags.push(format!(
                        "map '{}': failed to parse {}: {e}",
                        map_id,
                        disp.display()
                    ));
                    MapObjects::default()
                }
            }
        } else {
            MapObjects::default()
        };

        maps.insert(
            map_id,
            ParsedMapSummary {
                width,
                height,
                collision_l0,
                objects,
                objects_path: sidecar_disp,
            },
        );
    }

    if let Some(entry_map) = entry_map {
        if !maps.contains_key(entry_map) {
            diags.push(format!(
                "game.entryMap '{}' does not match any map with map.tmx.json under {}",
                entry_map,
                maps_disp.display()
            ));
        }
    }

    let gfx_rel_root = gfx_dir_rel(manifest);
    let gfx_disp = vfs_display_path(files, &gfx_rel_root);
    let battle = manifest.battle.as_ref();
    let enemy_table = battle
        .and_then(|b| b.enemies.as_ref())
        .map(|r| r.table.as_str());
    let enc_table = battle
        .and_then(|b| b.encounters.as_ref())
        .map(|r| r.table.as_str());
    let check_battle_ids = strict
        || enemy_table.is_some_and(|t| tables.has_dir(t))
        || enc_table.is_some_and(|t| tables.has_dir(t));

    for (map_id, summary) in &maps {
        let loc = summary
            .objects_path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| map_id.clone());

        for warp in &summary.objects.warps {
            if !summary.in_bounds(warp.x, warp.y) {
                diags.push(format!(
                    "map '{}' ({loc}): warp source ({}, {}) is outside map bounds {}x{}",
                    map_id, warp.x, warp.y, summary.width, summary.height
                ));
            }
            let dest_name = warp.dest_map.as_str();
            if dest_name.is_empty() {
                continue;
            }
            let Some(dest_map) = maps.get(dest_name) else {
                diags.push(format!(
                    "map '{}' ({loc}): warp at ({}, {}) targets nonexistent map '{}'",
                    map_id, warp.x, warp.y, dest_name
                ));
                continue;
            };
            if !dest_map.in_bounds(warp.dest_x, warp.dest_y) {
                diags.push(format!(
                    "map '{}' ({loc}): warp at ({}, {}) targets '{}' ({}, {}) outside destination bounds {}x{}",
                    map_id,
                    warp.x,
                    warp.y,
                    dest_name,
                    warp.dest_x,
                    warp.dest_y,
                    dest_map.width,
                    dest_map.height
                ));
            } else if dest_map.is_blocked(warp.dest_x, warp.dest_y) {
                diags.push(format!(
                    "map '{}' ({loc}): warp at ({}, {}) targets '{}' ({}, {}) which is blocked by collision",
                    map_id, warp.x, warp.y, dest_name, warp.dest_x, warp.dest_y
                ));
            }
        }

        for npc in &summary.objects.npcs {
            if !summary.in_bounds(npc.x, npc.y) {
                diags.push(format!(
                    "map '{}' ({loc}): NPC #{} ('{}') at ({}, {}) is outside map bounds {}x{}",
                    map_id, npc.id, npc.name, npc.x, npc.y, summary.width, summary.height
                ));
            }
            let sprite = npc.sprite.trim();
            if !sprite.is_empty() {
                let gfx_rel = manifest.gfx_root.as_deref().unwrap_or("gfx");
                let candidates = walk_sheet_candidates(gfx_rel, sprite);
                let found =
                    !candidates.is_empty() && candidates.iter().any(|rel| files.exists(rel));
                if !found {
                    let expected = candidates
                        .first()
                        .map(|c| vfs_display_path(files, c))
                        .unwrap_or_else(|| gfx_disp.join(sprite));
                    diags.push(format!(
                        "map '{}' ({loc}): NPC #{} ('{}') references missing sprite '{}' (expected e.g. {})",
                        map_id,
                        npc.id,
                        npc.name,
                        sprite,
                        expected.display()
                    ));
                }
            }
        }

        if let Some(enc_cfg) = &summary.objects.encounters {
            for (z_idx, zone) in enc_cfg.zones.iter().enumerate() {
                let x_start = i64::from(zone.x);
                let y_start = i64::from(zone.y);
                let x_end = x_start + i64::from(zone.w);
                let y_end = y_start + i64::from(zone.h);
                if zone.w <= 0 || zone.h <= 0 {
                    diags.push(format!(
                        "map '{}' ({loc}): encounter zone #{z_idx} has non-positive size {}x{}",
                        map_id, zone.w, zone.h
                    ));
                } else if x_end > i64::from(i32::MAX) || y_end > i64::from(i32::MAX) {
                    diags.push(format!(
                        "map '{}' ({loc}): encounter zone #{z_idx} ({}, {}, {}x{}) overflows 32-bit tile coordinate bounds",
                        map_id, zone.x, zone.y, zone.w, zone.h
                    ));
                } else if x_start >= i64::from(summary.width)
                    || y_start >= i64::from(summary.height)
                    || x_end <= 0
                    || y_end <= 0
                {
                    diags.push(format!(
                        "map '{}' ({loc}): encounter zone #{z_idx} ({}, {}, {}x{}) lies outside map bounds {}x{}",
                        map_id, zone.x, zone.y, zone.w, zone.h, summary.width, summary.height
                    ));
                }
                if check_battle_ids {
                    for entry in &zone.table {
                        let valid_enemy =
                            enemy_table.is_some_and(|t| tables.contains(t, &entry.id));
                        let valid_enc = enc_table.is_some_and(|t| tables.contains(t, &entry.id));
                        if !valid_enemy && !valid_enc {
                            diags.push(format!(
                                "map '{}' ({loc}): encounter zone #{z_idx} references unknown enemy/encounter id '{}'",
                                map_id, entry.id
                            ));
                        }
                    }
                }
            }
        }
    }

    maps
}

// ── Scene AST cross-reference checks (`startBattle`, `openShop`, audio, warp) ─

/// Discover known runtime audio track IDs under `<dataRoot>/<audioDir>/` over [`ProjectFiles`].
pub fn discover_audio_tracks_files(
    manifest: &Manifest,
    files: &dyn ProjectFiles,
    diags: &mut Vec<String>,
) -> (bool, HashSet<String>) {
    let audio_rel = join_path(&manifest.data_root, manifest.audio_dir_rel());
    let mut ids = HashSet::new();
    if !vfs_dir_exists(files, &audio_rel) {
        return (false, ids);
    }

    let mut chiptune_ids = HashSet::new();
    let mut modern_ids = HashSet::new();
    let mut chiptune_failed = false;

    for full_rel in files.list(&audio_rel) {
        let posix = if audio_rel.is_empty() {
            Some(full_rel.as_str())
        } else {
            full_rel
                .strip_prefix(&audio_rel)
                .and_then(|s| s.strip_prefix('/'))
        };
        let Some(posix) = posix else { continue };
        match classify_audio_asset_path(posix) {
            AudioAssetKind::ChiptuneJson => match files.read_bytes(&full_rel) {
                Ok(bytes) => match parse_chiptune_track_id(&bytes) {
                    Ok(id) => {
                        chiptune_ids.insert(id);
                    }
                    Err(err) => {
                        chiptune_failed = true;
                        diags.push(format!(
                            "audio track '{posix}': invalid chiptune TrackDef JSON ({err})"
                        ));
                    }
                },
                Err(err) => {
                    chiptune_failed = true;
                    diags.push(format!(
                        "audio track '{posix}': failed to read chiptune JSON ({err})"
                    ));
                }
            },
            AudioAssetKind::ModernTrack { track_id, .. } => {
                modern_ids.insert(track_id);
            }
            AudioAssetKind::Reserved | AudioAssetKind::Other => {}
        }
    }

    if !chiptune_failed {
        ids.extend(chiptune_ids);
    }
    ids.extend(modern_ids);
    (true, ids)
}

/// On-disk convenience wrapper for [`discover_audio_tracks_files`].
#[cfg(not(target_arch = "wasm32"))]
pub fn discover_audio_tracks(
    manifest: &Manifest,
    root: &Path,
    diags: &mut Vec<String>,
) -> (bool, HashSet<String>) {
    let disk = DiskFiles::new(root);
    discover_audio_tracks_files(manifest, &disk, diags)
}

struct SceneCall<'a> {
    name: &'a str,
    args: &'a [Expression],
    span: &'a SourceSpan,
}

fn collect_expr_calls<'a>(
    expr: &'a Expression,
    span: &'a SourceSpan,
    storylines: &HashSet<&str>,
    out: &mut Vec<SceneCall<'a>>,
) {
    match expr {
        Expression::Call { callee, args } => {
            if !storylines.contains(callee.as_str()) {
                let short = callee.strip_prefix("game.").unwrap_or(callee.as_str());
                out.push(SceneCall {
                    name: short,
                    args,
                    span,
                });
            }
            for a in args {
                collect_expr_calls(a, span, storylines, out);
            }
        }
        Expression::ArrayLit(items) => {
            for a in items {
                collect_expr_calls(a, span, storylines, out);
            }
        }
        Expression::ObjectLit(entries) => {
            for (_, v) in entries {
                collect_expr_calls(v, span, storylines, out);
            }
        }
        Expression::UnaryOp { operand, .. } => collect_expr_calls(operand, span, storylines, out),
        Expression::BinaryOp { left, right, .. } => {
            collect_expr_calls(left, span, storylines, out);
            collect_expr_calls(right, span, storylines, out);
        }
        Expression::TernaryOp {
            condition,
            then_expr,
            else_expr,
        } => {
            collect_expr_calls(condition, span, storylines, out);
            collect_expr_calls(then_expr, span, storylines, out);
            collect_expr_calls(else_expr, span, storylines, out);
        }
        _ => {}
    }
}

fn collect_stmt_calls<'a>(
    stmts: &'a [StoryStmt],
    storylines: &HashSet<&str>,
    out: &mut Vec<SceneCall<'a>>,
) {
    for stmt in stmts {
        match stmt {
            StoryStmt::Command { name, args, span } => {
                if !storylines.contains(name.as_str()) {
                    let short = name.strip_prefix("game.").unwrap_or(name.as_str());
                    out.push(SceneCall {
                        name: short,
                        args,
                        span,
                    });
                }
                for a in args {
                    collect_expr_calls(a, span, storylines, out);
                }
            }
            StoryStmt::Assign { value, span, .. } => {
                collect_expr_calls(value, span, storylines, out);
            }
            StoryStmt::If {
                condition,
                then_branch,
                else_branch,
                span,
            } => {
                collect_expr_calls(condition, span, storylines, out);
                collect_stmt_calls(then_branch, storylines, out);
                collect_stmt_calls(else_branch, storylines, out);
            }
            StoryStmt::Choice { options, .. } => {
                for opt in options {
                    collect_stmt_calls(&opt.body, storylines, out);
                }
            }
            StoryStmt::Each {
                source, body, span, ..
            } => {
                collect_expr_calls(source, span, storylines, out);
                collect_stmt_calls(body, storylines, out);
            }
            _ => {}
        }
    }
}

fn validate_scene_references(
    manifest: &Manifest,
    files: &dyn ProjectFiles,
    scenes: &[GameScene],
    tables: &LoadedTableIndex,
    maps: &BTreeMap<String, ParsedMapSummary>,
    strict: bool,
    diags: &mut Vec<String>,
    warnings: &mut Vec<String>,
) {
    let (audio_dir_exists, audio_tracks) = discover_audio_tracks_files(manifest, files, diags);
    let battle = manifest.battle.as_ref();
    let enemy_table = battle
        .and_then(|b| b.enemies.as_ref())
        .map(|r| r.table.as_str());
    let enc_table = battle
        .and_then(|b| b.encounters.as_ref())
        .map(|r| r.table.as_str());
    let items_table = battle
        .and_then(|b| b.items.as_ref())
        .map(|r| r.table.as_str());

    let have_battle_records = enemy_table.is_some_and(|t| tables.has_records(t))
        || enc_table.is_some_and(|t| tables.has_records(t));
    let have_item_records = items_table.is_some_and(|t| tables.has_records(t));

    for scene in scenes {
        if !maps.is_empty() {
            for storyline in &scene.storylines {
                for trig in &storyline.triggers {
                    if !trig.map.is_empty() && !maps.contains_key(&trig.map) {
                        warnings.push(format!(
                            "{}:{}: storyline '{}' @trigger references unknown map '{}'",
                            trig.span.file, trig.span.line_start, storyline.name, trig.map
                        ));
                    }
                }
            }
        }

        let storylines: HashSet<&str> = scene.storylines.iter().map(|s| s.name.as_str()).collect();
        let mut calls = Vec::new();
        if let Some(on_load) = &scene.on_load {
            collect_stmt_calls(&on_load.statements, &storylines, &mut calls);
        }
        for storyline in &scene.storylines {
            collect_stmt_calls(&storyline.statements, &storylines, &mut calls);
        }

        for call in calls {
            let loc = format!("{}:{}", call.span.file, call.span.line_start);
            match call.name {
                "startBattle" | "startWildBattle" => {
                    let Some(Expression::StringLit(target_id)) = call.args.first() else {
                        continue;
                    };
                    if battle.is_none() {
                        warnings.push(format!(
                            "{loc}: {}(\"{target_id}\") called, but manifest has no 'battle' section",
                            call.name
                        ));
                        continue;
                    }
                    let known_enemy = enemy_table.is_some_and(|t| tables.contains(t, target_id));
                    let known_enc = enc_table.is_some_and(|t| tables.contains(t, target_id));
                    if !known_enemy && !known_enc {
                        let msg = format!(
                            "{loc}: {}(\"{target_id}\") references unknown encounter/enemy id '{target_id}'",
                            call.name
                        );
                        if have_battle_records || strict {
                            diags.push(msg);
                        } else {
                            warnings.push(msg);
                        }
                    }
                }
                "openShop" => {
                    let Some(Expression::ArrayLit(items)) = call.args.first() else {
                        continue;
                    };
                    if let Some(item_t) = items_table {
                        for item_expr in items {
                            if let Expression::StringLit(item_id) = item_expr {
                                if !tables.contains(item_t, item_id) {
                                    let msg = format!(
                                        "{loc}: openShop references unknown item id '{item_id}' in table '{item_t}'"
                                    );
                                    if have_item_records || strict {
                                        diags.push(msg);
                                    } else {
                                        warnings.push(msg);
                                    }
                                }
                            }
                        }
                    } else {
                        warnings.push(format!(
                            "{loc}: openShop([...]) called, but manifest has no battle.items table configured"
                        ));
                    }
                }
                "playMusic" | "playSound" => {
                    let Some(Expression::StringLit(track_id)) = call.args.first() else {
                        continue;
                    };
                    if track_id.is_empty() {
                        continue;
                    }
                    if !audio_tracks.contains(track_id) {
                        let msg = format!(
                            "{loc}: {}(\"{track_id}\") references missing audio track '{track_id}'",
                            call.name
                        );
                        if (audio_dir_exists && !audio_tracks.is_empty()) || strict {
                            diags.push(msg);
                        } else {
                            warnings.push(msg);
                        }
                    }
                }
                "warpTo" => {
                    let check_u8_coord = |arg: Option<&Expression>,
                                          axis: &str,
                                          diags: &mut Vec<String>|
                     -> Option<u8> {
                        let val = static_numeric_literal(arg?)?;
                        if val.is_finite() && val.fract() == 0.0 && (0.0..=255.0).contains(&val) {
                            Some(val as u8)
                        } else {
                            diags.push(format!(
                                "{loc}: warpTo {axis} coordinate {val} must be an integer in 0..=255"
                            ));
                            None
                        }
                    };
                    let ux = check_u8_coord(call.args.get(1), "x", diags);
                    let uy = check_u8_coord(call.args.get(2), "y", diags);
                    let Some(Expression::StringLit(dest_map)) = call.args.first() else {
                        continue;
                    };
                    match maps.get(dest_map) {
                        None => {
                            let msg = format!(
                                "{loc}: warpTo(\"{dest_map}\", ...) targets nonexistent map '{dest_map}'"
                            );
                            if !maps.is_empty() || strict {
                                diags.push(msg);
                            } else {
                                warnings.push(msg);
                            }
                        }
                        Some(m) => {
                            if let (Some(ix), Some(iy)) = (ux, uy) {
                                if !m.in_bounds(i32::from(ix), i32::from(iy)) {
                                    diags.push(format!(
                                        "{loc}: warpTo(\"{dest_map}\", {ix}, {iy}) is outside destination bounds {}x{}",
                                        m.width, m.height
                                    ));
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

fn static_numeric_literal(expr: &Expression) -> Option<f64> {
    match expr {
        Expression::NumberLit(n) => Some(*n),
        Expression::UnaryOp {
            op: dotzuki_engine_dsl::ast::UnaryOp::Neg,
            operand,
        } => static_numeric_literal(operand).map(|v| -v),
        _ => None,
    }
}

/// Compile-check a proposed `.scene` edit against the full project DSL file set
/// over any [`ProjectFiles`] VFS (resolving relative `@import "..."` directives
/// and cross-file `@trigger` route conflicts in memory).
pub fn check_scene_in_files(
    files: &dyn ProjectFiles,
    manifest: &Manifest,
    target_rel: &str,
    content: &str,
) -> Vec<String> {
    check_scene_in_files_with_label(files, manifest, target_rel, target_rel, content)
}

fn check_scene_in_files_with_label(
    files: &dyn ProjectFiles,
    manifest: &Manifest,
    target_rel: &str,
    display_label: &str,
    content: &str,
) -> Vec<String> {
    let target_key = normalize_rel_posix(target_rel).unwrap_or_else(|| {
        target_rel
            .replace('\\', "/")
            .trim_start_matches("./")
            .to_string()
    });
    let mut baseline_files: Vec<(String, String, String)> = Vec::new();
    let mut proposed_files: Vec<(String, String, String)> = Vec::new();
    let mut seen_paths = HashSet::new();
    let mut replaced = false;

    for dir in manifest.dsl_dirs_rel() {
        let norm_dir = normalize_rel_posix(&dir).unwrap_or_default();
        for raw_path in files.list(&dir) {
            let Some(path) = normalize_rel_posix(&raw_path) else {
                continue;
            };
            let Some(ext) = dsl_extension_in_dir(&norm_dir, &path) else {
                continue;
            };
            let ext = ext.to_string();
            if !seen_paths.insert(path.clone()) {
                continue;
            }
            if path == target_key {
                if let Ok(bytes) = files.read_bytes(&raw_path) {
                    if let Ok(existing) = std::str::from_utf8(&bytes) {
                        baseline_files.push((ext, path.clone(), existing.to_string()));
                    }
                }
                proposed_files.push(("scene".to_string(), path, content.to_string()));
                replaced = true;
            } else if let Ok(bytes) = files.read_bytes(&raw_path) {
                if let Ok(existing) = std::str::from_utf8(&bytes) {
                    let s = existing.to_string();
                    baseline_files.push((ext.clone(), path.clone(), s.clone()));
                    proposed_files.push((ext, path, s));
                }
            }
        }
    }
    if !replaced {
        proposed_files.push(("scene".to_string(), target_key.clone(), content.to_string()));
    }

    let baseline_report = compile_files_with_scene_asts(&baseline_files, None, |_| {});
    let baseline_diags: HashSet<&str> = baseline_report
        .diagnostics
        .iter()
        .map(String::as_str)
        .collect();

    let proposed_report = compile_files_with_scene_asts(&proposed_files, None, |_| {});
    let target_fail_prefix = format!("Failed to compile {}: ", target_key);
    let target_scene_names: HashSet<&str> = proposed_report
        .scenes
        .iter()
        .filter(|(_, _, source_path)| source_path == &target_key)
        .map(|(name, _, _)| name.as_str())
        .collect();
    let target_storylines: Vec<String> = proposed_report
        .routes
        .iter()
        .filter(|r| {
            r.scene
                .as_deref()
                .is_some_and(|s| target_scene_names.contains(s))
        })
        .map(|r| format!("@storyline(\"{}\")", r.storyline))
        .collect();

    let relevant_diags: Vec<String> = proposed_report
        .diagnostics
        .iter()
        .filter(|d| {
            d.starts_with(&target_fail_prefix)
                || d.contains(&target_key)
                || !baseline_diags.contains(d.as_str())
                || (d.starts_with("CONFLICT:")
                    && target_storylines.iter().any(|pat| d.contains(pat)))
        })
        .cloned()
        .collect();
    if !relevant_diags.is_empty() {
        return relevant_diags;
    }
    if target_scene_names.is_empty() {
        return vec![format!("{display_label}: expected a `game_scene` document")];
    }
    Vec::new()
}

/// On-disk convenience wrapper for [`check_scene_in_files`].
#[cfg(not(target_arch = "wasm32"))]
pub fn check_scene_in_project(
    root: &Path,
    manifest: &Manifest,
    target_abs: &Path,
    content: &str,
) -> Vec<String> {
    let canon_root = std::fs::canonicalize(root).ok();
    let target_key = to_project_rel_posix(root, canon_root.as_deref(), target_abs);
    let label = target_abs
        .strip_prefix(root)
        .unwrap_or(target_abs)
        .display()
        .to_string();
    let disk = DiskFiles::new(root);
    check_scene_in_files_with_label(&disk, manifest, &target_key, &label, content)
}

/// Validate the manifest's `battle` section against the data activity's table
/// definitions and the rules file over [`ProjectFiles`].
pub fn battle_diagnostics_files(manifest: &Manifest, files: &dyn ProjectFiles) -> Vec<String> {
    let Some(battle) = &manifest.battle else {
        return Vec::new();
    };
    let mut diags = Vec::new();

    let party = battle
        .party
        .as_ref()
        .and_then(|r| resolve_table(manifest, "battle.party.table", &r.table, &mut diags));
    let enemies = battle
        .enemies
        .as_ref()
        .and_then(|r| resolve_table(manifest, "battle.enemies.table", &r.table, &mut diags));
    let skills = battle
        .skills
        .as_ref()
        .and_then(|s| resolve_table(manifest, "battle.skills.table", &s.table, &mut diags));
    let items = battle
        .items
        .as_ref()
        .and_then(|i| resolve_table(manifest, "battle.items.table", &i.table, &mut diags));
    let encounters = battle
        .encounters
        .as_ref()
        .and_then(|e| resolve_table(manifest, "battle.encounters.table", &e.table, &mut diags));

    let stats = battle.stats.clone().unwrap_or_default();
    for (what, table) in [("party", &party), ("enemies", &enemies)] {
        let Some(table) = table.as_ref() else {
            continue;
        };
        for (role, field) in [
            ("hp", &stats.hp),
            ("attack", &stats.attack),
            ("defense", &stats.defense),
            ("speed", &stats.speed),
        ] {
            require_field(
                &mut diags,
                &format!("battle.stats.{role}"),
                field.as_str(),
                table,
                what,
            );
        }
        if let Some(resource) = &battle.resource {
            require_field(
                &mut diags,
                "battle.resource",
                resource.as_str(),
                table,
                what,
            );
        }
        let skills_field = battle
            .skills
            .as_ref()
            .map(|s| s.field.as_str())
            .unwrap_or(crate::manifest::DEFAULT_SKILLS_FIELD);
        if battle.skills.is_some() {
            require_field(&mut diags, "battle.skills.field", skills_field, table, what);
        }
    }

    if let (Some(skill_cfg), Some(table)) = (&battle.skills, &skills) {
        require_field(
            &mut diags,
            "battle.skills.categoryField",
            skill_cfg.category_field.as_str(),
            table,
            "skills",
        );
        require_field(
            &mut diags,
            "battle.skills.costField",
            skill_cfg.cost_field.as_str(),
            table,
            "skills",
        );
    }

    if let (Some(item_cfg), Some(table)) = (&battle.items, &items) {
        require_field(
            &mut diags,
            "battle.items.healField",
            item_cfg.heal_field.as_str(),
            table,
            "items",
        );
        for (label, opt_field) in [
            ("battle.items.mpField", &item_cfg.mp_field),
            ("battle.items.reviveField", &item_cfg.revive_field),
            ("battle.items.cureField", &item_cfg.cure_field),
        ] {
            if let Some(field) = opt_field {
                require_field(&mut diags, label, field.as_str(), table, "items");
            }
        }
    }

    if let Some(table) = &encounters {
        require_field(
            &mut diags,
            "battle.encounters",
            "enemies",
            table,
            "encounters",
        );
    }

    let rules_raw = battle.rules.as_deref().unwrap_or(DEFAULT_RULES_FILE);
    let rules_rel = rules_raw.strip_prefix("./").unwrap_or(rules_raw);
    let rules_disp = vfs_display_path(files, rules_rel);
    if files.exists(rules_rel) {
        match files.read_bytes(rules_rel) {
            Ok(bytes) => match std::str::from_utf8(&bytes) {
                Ok(text) => {
                    for d in validate_ruleset(text) {
                        diags.push(format!("battle.rules '{}': {d}", rules_disp.display()));
                    }
                }
                Err(e) => diags.push(format!("failed to read {}: {e}", rules_disp.display())),
            },
            Err(e) => diags.push(format!("failed to read {}: {e}", rules_disp.display())),
        }
    } else if battle.rules.is_some() {
        diags.push(format!(
            "battle.rules '{}' not found — battles would run with an empty type chart",
            rules_disp.display()
        ));
    }

    diags
}

/// On-disk convenience wrapper for [`battle_diagnostics_files`].
#[cfg(not(target_arch = "wasm32"))]
pub fn battle_diagnostics(manifest: &Manifest, root: &Path) -> Vec<String> {
    let disk = DiskFiles::new(root);
    battle_diagnostics_files(manifest, &disk)
}

fn resolve_table(
    manifest: &Manifest,
    key: &str,
    table_id: &str,
    diags: &mut Vec<String>,
) -> Option<TableDef> {
    let table = manifest.data_table(table_id);
    if table.is_none() {
        diags.push(format!("{key} '{table_id}' is not a declared data table"));
    }
    table
}

fn require_field(diags: &mut Vec<String>, key: &str, field: &str, table: &TableDef, what: &str) {
    if !table.fields.iter().any(|f| f == field) {
        diags.push(format!(
            "{key} '{field}' is not a field of the {what} table '{}'",
            table.id
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vfs::MemoryFiles;

    #[test]
    fn diagnose_files_runs_purely_in_memory_without_disk_io() {
        let manifest = serde_json::json!({
            "name": "InMemoryGame",
            "dataRoot": "./data",
            "activities": [
                {
                    "id": "data",
                    "type": "data",
                    "config": {
                        "tables": [
                            { "id": "heroes", "dir": "heroes", "fields": ["name", "hp", "atk", "def", "spd", "mp"] },
                            { "id": "monsters", "dir": "monsters", "fields": ["name", "hp", "atk", "def", "spd", "mp"] },
                            { "id": "encounters", "dir": "encounters", "fields": ["name", "enemies"] }
                        ]
                    }
                }
            ],
            "game": { "scenesDir": "assets/scenes", "entryScene": "Main" },
            "battle": {
                "party": { "table": "heroes" },
                "enemies": { "table": "monsters" },
                "encounters": { "table": "encounters" },
                "stats": { "hp": "hp", "attack": "atk", "defense": "def", "speed": "spd" },
                "resource": "mp"
            }
        });

        let mut files = HashMap::new();
        files.insert(
            ".dotzuki-editor.json".to_string(),
            serde_json::to_vec(&manifest).unwrap(),
        );
        files.insert(
            "assets/scenes/Main.scene".to_string(),
            b"game_scene Main {\n  @storylines {\n    startBattle(\"slime-pack\")\n  }\n}\n"
                .to_vec(),
        );
        files.insert(
            "data/heroes/aria.json".to_string(),
            br#"{"id":"aria","name":"Aria","hp":50,"atk":12,"def":10,"spd":14,"mp":20}"#.to_vec(),
        );
        files.insert(
            "data/monsters/slime.json".to_string(),
            br#"{"id":"slime","name":"Slime","hp":30,"atk":8,"def":6,"spd":5,"mp":0}"#.to_vec(),
        );
        files.insert(
            "data/encounters/slime-pack.json".to_string(),
            br#"{"id":"slime-pack","name":"Slimes","enemies":["slime"]}"#.to_vec(),
        );
        files.insert(
            "data/rules.ron".to_string(),
            br#"Ruleset(stats:["hp","attack","defense","speed"], types:["Fire"], resources:["mp"], type_chart:[], effects:[])"#.to_vec(),
        );

        let mem = MemoryFiles::new(files.clone());
        let ok_diags = diagnose_files(&mem, true).unwrap();
        assert_eq!(
            ok_diags.total(),
            0,
            "expected clean check: {:?}",
            ok_diags.to_json_summary()
        );

        // Inject a broken encounter foreign key and broken scene battle reference in memory!
        files.insert(
            "data/encounters/slime-pack.json".to_string(),
            br#"{"id":"slime-pack","name":"Slimes","enemies":["missing-dragon"]}"#.to_vec(),
        );
        files.insert(
            "assets/scenes/Main.scene".to_string(),
            b"game_scene Main {\n  @storylines {\n    startBattle(\"ghost-encounter\")\n  }\n}\n"
                .to_vec(),
        );
        let broken_mem = MemoryFiles::new(files);
        let broken = diagnose_files(&broken_mem, true).unwrap();
        assert!(
            broken
                .data_diags
                .iter()
                .any(|d| d.contains("missing-dragon")),
            "expected foreign-key diagnostic, got {:?}",
            broken.data_diags
        );
        assert!(
            broken
                .scene_diags
                .iter()
                .any(|d| d.contains("ghost-encounter")),
            "expected scene cross-reference diagnostic, got {:?}",
            broken.scene_diags
        );
    }

    #[test]
    fn check_validates_manifest_theme_normalizes_scene_paths_and_requires_dot_extensions() {
        // 1. Unknown `game.theme` produces a blocking DSL/theme diagnostic (L6),
        //    configured `.hidden_scenes` directory is honored (L5), and a bare
        //    `"scene"` filename without a dot extension is ignored (L5).
        let manifest_json = serde_json::json!({
            "name": "ThemeAndPathCheck",
            "dataRoot": "./data",
            "activities": [],
            "game": {
                "scenesDir": ".hidden_scenes",
                "entryScene": "Intro",
                "theme": "missing_palette"
            }
        });
        let mut files = HashMap::new();
        files.insert(
            ".dotzuki-editor.json".to_string(),
            serde_json::to_vec(&manifest_json).unwrap(),
        );
        files.insert(
            ".hidden_scenes/Intro.scene".to_string(),
            b"game_scene Intro {\n  @theme twilight {\n    surface = \"#102030\"\n  }\n  @storylines {\n    @speaker(\"Guide\") {\n      \"Hi!\"\n    }\n  }\n}\n"
                .to_vec(),
        );
        // Bare `"scene"` filename (no `.` before `scene`) contains invalid DSL syntax;
        // `dsl_extension_in_dir` must NOT treat it as a `.scene` file!
        files.insert(
            ".hidden_scenes/scene".to_string(),
            b"THIS IS NOT A DSL FILE {{{{".to_vec(),
        );

        let mem = MemoryFiles::new(files.clone());
        let bad_theme = diagnose_files(&mem, false).unwrap();
        assert_eq!(bad_theme.report.diagnostics.len(), 1);
        assert!(
            bad_theme.report.diagnostics[0].contains("missing_palette")
                && bad_theme.report.diagnostics[0].contains("twilight"),
            "expected unknown game.theme diagnostic listing `twilight`, got {:?}",
            bad_theme.report.diagnostics
        );

        // Selecting `"twilight"` clears all diagnostics!
        let ok_manifest_json = serde_json::json!({
            "name": "ThemeAndPathCheck",
            "dataRoot": "./data",
            "activities": [],
            "game": {
                "scenesDir": ".hidden_scenes",
                "entryScene": "Intro",
                "theme": "twilight"
            }
        });
        files.insert(
            ".dotzuki-editor.json".to_string(),
            serde_json::to_vec(&ok_manifest_json).unwrap(),
        );
        let ok_mem = MemoryFiles::new(files);
        let ok_diag = diagnose_files(&ok_mem, false).unwrap();
        assert_eq!(ok_diag.total(), 0, "{:?}", ok_diag.to_json_summary());

        // 2. `check_scene_in_files` normalizes backslashes and `..` segments so an
        //    unnormalized target path replaces `.hidden_scenes/Intro.scene` in place
        //    instead of compiling a duplicate `game_scene Intro` (M11).
        let manifest: Manifest = serde_json::from_value(ok_manifest_json).unwrap();
        let draft_diags = check_scene_in_files(
            &ok_mem,
            &manifest,
            r".hidden_scenes\sub\..\Intro.scene",
            "game_scene Intro {\n  @storylines {\n    @speaker(\"Guide\") {\n      \"Updated draft!\"\n    }\n  }\n}\n",
        );
        assert!(
            draft_diags.is_empty(),
            "normalized target_rel must replace Intro.scene in place without duplicate-scene errors: {draft_diags:?}"
        );
    }
}
