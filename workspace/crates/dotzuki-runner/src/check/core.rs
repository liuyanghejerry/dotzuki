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

