//! `dotzuki check` — compile every DSL file in a game project (in memory),
//! validate battle rules, data-table records & schemas, foreign keys, map
//! warps/collision/encounters/sprites, and `.scene` AST cross-references.
//! Exit code 0 when clean, 1 when any error diagnostic fires.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use dotzuki_engine_dsl::ast::{Expression, GameScene, SourceSpan, StoryStmt};
use dotzuki_engine_dsl::compiler::{
    compile_dirs, compile_files_with_scene_asts, discover_dsl_files, CompileReport,
};
use dotzuki_runner::manifest::{Manifest, TableDef, DEFAULT_RULES_FILE};
use dotzuki_runner::map::{MapObjects, LEGACY_SIDECAR, OBJECTS_SIDECAR};
use serde::Serialize;

/// Options controlling `dotzuki check`.
#[derive(Debug, Clone, Copy, Default)]
pub struct CheckOptions {
    /// Promote cross-reference warnings (e.g. missing audio tracks when
    /// `data/audio/` is absent, or references against empty tables) to errors.
    pub strict: bool,
    /// Emit structured JSON diagnostics on stdout instead of human prose.
    pub json: bool,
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

    /// Convert to a structured JSON summary (used by `--json` and `dotzuki mcp`).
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

/// Load the project manifest and compute all diagnostics without printing.
pub fn diagnose(dir: &Path) -> Result<ProjectDiagnostics> {
    diagnose_with_options(dir, false)
}

/// Load the project manifest and compute all diagnostics with `strict` mode control.
pub fn diagnose_with_options(dir: &Path, strict: bool) -> Result<ProjectDiagnostics> {
    let manifest_path = dir.join(".dotzuki-editor.json");
    if !manifest_path.is_file() {
        bail!(
            "No .dotzuki-editor.json found in {} — not a jrpg game project",
            dir.display()
        );
    }
    let text = fs::read_to_string(&manifest_path)
        .with_context(|| format!("failed to read {}", manifest_path.display()))?;
    let manifest: Manifest = serde_json::from_str(&text)
        .with_context(|| format!("failed to parse {}", manifest_path.display()))?;

    let dirs = manifest.dsl_dirs(dir);
    let (report, scene_asts) = compile_dirs_capturing_asts(dir, &dirs);
    let battle_diags = battle_diagnostics(&manifest, dir);

    let mut data_diags = Vec::new();
    let mut map_diags = Vec::new();
    let mut scene_diags = Vec::new();
    let mut warnings = Vec::new();

    let table_index =
        validate_data_records_and_fks(&manifest, dir, strict, &mut data_diags, &mut warnings);
    let map_index = validate_maps(
        &manifest,
        dir,
        &table_index,
        strict,
        &mut map_diags,
        &mut warnings,
    );
    validate_scene_references(
        &manifest,
        dir,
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
        dsl_dirs: dirs,
        report,
        battle_diags,
        data_diags,
        map_diags,
        scene_diags,
        warnings,
    })
}

/// Convert an on-disk DSL path under `project_root` into a project-relative
/// forward-slash POSIX path so `@import "..."` traversal boundaries in
/// `dotzuki check` and `dotzuki mcp` match `LoadedProject::compile_project_dsl`
/// regardless of whether the CLI was invoked with a relative or absolute dir.
pub(crate) fn to_project_rel_posix(
    project_root: &Path,
    canon_root: Option<&Path>,
    raw_path: &Path,
) -> String {
    if let Ok(rel) = raw_path.strip_prefix(project_root) {
        let joined = rel
            .components()
            .filter(|c| !matches!(c, std::path::Component::CurDir))
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/");
        if !joined.is_empty() && !joined.starts_with("..") {
            return joined;
        }
    }
    if let Some(croot) = canon_root {
        let resolved = fs::canonicalize(raw_path).or_else(|_| {
            let parent = raw_path.parent().context("no parent")?;
            let fname = raw_path.file_name().context("no file_name")?;
            Ok::<PathBuf, anyhow::Error>(fs::canonicalize(parent)?.join(fname))
        });
        if let Ok(cpath) = resolved {
            if let Ok(rel) = cpath.strip_prefix(croot) {
                let joined = rel
                    .components()
                    .filter(|c| !matches!(c, std::path::Component::CurDir))
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join("/");
                if !joined.is_empty() {
                    return joined;
                }
            }
        }
    }
    raw_path
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

/// Compile DSL directories while capturing parsed [`GameScene`] ASTs so
/// `.scene` cross-reference checks don't have to lex/parse a second time.
fn compile_dirs_capturing_asts(
    project_root: &Path,
    dirs: &[PathBuf],
) -> (CompileReport, Vec<GameScene>) {
    let canon_root = fs::canonicalize(project_root).ok();
    let mut raw_files: Vec<(String, String, String)> = Vec::new();
    let mut read_errs: Vec<String> = Vec::new();
    let mut seen_paths = HashSet::new();
    for dir in dirs {
        if !dir.is_dir() {
            continue;
        }
        for (ext, file_path) in discover_dsl_files(dir) {
            let rel_key =
                to_project_rel_posix(project_root, canon_root.as_deref(), Path::new(&file_path));
            if !seen_paths.insert(rel_key.clone()) {
                continue;
            }
            match fs::read_to_string(&file_path) {
                Ok(content) => raw_files.push((ext, rel_key, content)),
                Err(e) => read_errs.push(format!("Failed to read {rel_key}: {e}")),
            }
        }
    }
    if raw_files.is_empty() && read_errs.is_empty() {
        let dir_refs: Vec<&Path> = dirs.iter().map(PathBuf::as_path).collect();
        return (compile_dirs(&dir_refs, None), Vec::new());
    }
    let mut scenes = Vec::new();
    let mut report = compile_files_with_scene_asts(&raw_files, None, |scene| {
        scenes.push(scene.clone());
    });
    report.diagnostics.extend(read_errs);
    (report, scenes)
}

#[allow(dead_code)]
pub fn run(dir: &Path) -> Result<()> {
    run_with_options(dir, &CheckOptions::default())
}

/// Validate a standalone `rules.ron` file using the runtime `dotzuki-rules`
/// deserializer and closed-vocabulary semantic validator (`dotzuki_runner::validate_ruleset`).
pub fn run_rules_only(rules_path: &Path, json_out: bool) -> Result<()> {
    let text = fs::read_to_string(rules_path)
        .with_context(|| format!("failed to read {}", rules_path.display()))?;
    let diags = dotzuki_runner::validate_ruleset(&text);
    if diags.is_empty() {
        if json_out {
            println!(r#"{{"ok":true,"diagnostics":[]}}"#);
        } else {
            println!("OK — valid ruleset ({})", rules_path.display());
        }
        Ok(())
    } else {
        if json_out {
            println!(
                "{}",
                serde_json::json!({
                    "ok": false,
                    "diagnostics": diags,
                })
            );
        } else {
            for d in &diags {
                eprintln!("error: {d}");
            }
        }
        std::process::exit(1);
    }
}

pub fn run_with_options(dir: &Path, opts: &CheckOptions) -> Result<()> {
    let diags = diagnose_with_options(dir, opts.strict)?;

    if opts.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&diags.to_json_summary())?
        );
        if diags.total() > 0 {
            std::process::exit(1);
        }
        return Ok(());
    }

    println!("Project: {} ({})", diags.manifest.name, dir.display());
    println!("DSL dirs:");
    for d in &diags.dsl_dirs {
        if d.is_dir() {
            println!("  {}", d.display());
        } else {
            println!("  {} (missing, skipped)", d.display());
        }
    }
    println!(
        "Compiled: {} scene(s), {} layout(s), {} theme(s), {} style(s) from {} file(s)",
        diags.report.scenes.len(),
        diags.report.ui_layouts.len(),
        diags.report.themes.len(),
        diags.report.styles.len(),
        diags.report.files.len()
    );

    for warn in &diags.warnings {
        eprintln!("warning: {warn}");
    }

    let total = diags.total();
    if total == 0 {
        if diags.warnings.is_empty() {
            println!("OK — no diagnostics");
        } else {
            println!("OK — 0 error(s), {} warning(s)", diags.warnings.len());
        }
        return Ok(());
    }
    for diag in diags.all() {
        eprintln!("error: {}", diag);
    }
    eprintln!("check failed: {} diagnostic(s)", total);
    std::process::exit(1);
}

// ── Rich schema + record validation & foreign keys ──────────────────────────

#[derive(Debug, Clone)]
pub(crate) struct RichFieldSchema {
    pub key: String,
    pub field_type: Option<String>,
    pub required: bool,
    pub options: Vec<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct RichTableSchema {
    pub id: String,
    pub dir: String,
    pub id_field: String,
    pub fields: Vec<RichFieldSchema>,
}

/// Extract rich field metadata (`type`, `required`, `options`) from the
/// manifest's `data` activity tables.
pub(crate) fn extract_rich_tables(manifest: &Manifest) -> Vec<RichTableSchema> {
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
pub(crate) fn validate_record_value(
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
        // The record ID may come from the filename stem when `id` is omitted in
        // hand-authored records (`None`), whereas an explicit `null` on a
        // required field or on `id_field` violates the record schema.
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
                        // "json" or custom types accept any valid JSON value.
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
    /// `table_id` → whether its directory exists on disk.
    dir_exists: HashMap<String, bool>,
    /// `table_id` → `(record_id → (file_path, json_value))`.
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

fn resolve_rel_path(root: &Path, base: &str, sub: &str) -> PathBuf {
    let base_clean = base.strip_prefix("./").unwrap_or(base);
    let sub_clean = sub.strip_prefix("./").unwrap_or(sub);
    if base_clean.is_empty() || base_clean == "." {
        root.join(sub_clean)
    } else {
        root.join(base_clean).join(sub_clean)
    }
}

fn validate_data_records_and_fks(
    manifest: &Manifest,
    root: &Path,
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
        let dir = resolve_rel_path(root, &manifest.data_root, &schema.dir);
        let exists = dir.is_dir();
        index.dir_exists.insert(schema.id.clone(), exists);
        let mut table_map = BTreeMap::new();
        if exists {
            if let Ok(entries) = fs::read_dir(&dir) {
                let mut paths: Vec<PathBuf> =
                    entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
                paths.sort();
                for path in paths {
                    if !path.is_file() || path.extension().and_then(|e| e.to_str()) != Some("json")
                    {
                        continue;
                    }
                    let stem = path
                        .file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let text = match fs::read_to_string(&path) {
                        Ok(t) => t,
                        Err(e) => {
                            diags.push(format!("failed to read {}: {e}", path.display()));
                            continue;
                        }
                    };
                    let val: serde_json::Value = match serde_json::from_str(&text) {
                        Ok(v) => v,
                        Err(e) => {
                            diags.push(format!("invalid JSON in {}: {e}", path.display()));
                            continue;
                        }
                    };
                    validate_record_value(
                        schema,
                        &format!("'{}' ({})", stem, path.display()),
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
                    // File stem is what dotzuki-runner's `Records` indexes by (`<dir>/<id>.json`),
                    // so insert under the stem (and warn if `record[idField]` disagrees!).
                    if rec_id != stem {
                        warnings.push(format!(
                            "data table '{}' record {}: '{}' field is '{}' but filename stem is '{}' (runtime looks up by filename stem)",
                            schema.id,
                            path.display(),
                            schema.id_field,
                            rec_id,
                            stem
                        ));
                    }
                    table_map.insert(stem, (path, val));
                }
            }
        }
        index.records.insert(schema.id.clone(), table_map);
    }

    // Foreign-key validation for `manifest.battle` tables when the referenced
    // target directories exist on disk (or `--strict` is active).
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
        .unwrap_or(dotzuki_runner::manifest::DEFAULT_SKILLS_FIELD);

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
                            for (req_lv, skill_id) in
                                dotzuki_runner::battle::parse_learnset_entries(val)
                            {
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

/// Maximum tile cells permitted when checking a TMX map (`1024 × 1024`,
/// matching MCP `inspect_map`) so malformed oversized dimensions cannot
/// trigger multi-gigabyte collision-grid allocations.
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

fn maps_dir_path(manifest: &Manifest, root: &Path) -> PathBuf {
    let maps_rel = manifest
        .activities
        .iter()
        .find(|a| a.kind == "map")
        .and_then(|a| a.config.get("mapsDir"))
        .and_then(|v| v.as_str())
        .unwrap_or(dotzuki_runner::project::DEFAULT_MAPS_DIR);
    resolve_rel_path(root, &manifest.data_root, maps_rel)
}

fn gfx_dir_path(manifest: &Manifest, root: &Path) -> PathBuf {
    let gfx = manifest.gfx_root.as_deref().unwrap_or("gfx");
    let clean = gfx.strip_prefix("./").unwrap_or(gfx);
    root.join(clean)
}

fn validate_maps(
    manifest: &Manifest,
    root: &Path,
    tables: &LoadedTableIndex,
    strict: bool,
    diags: &mut Vec<String>,
    _warnings: &mut Vec<String>,
) -> BTreeMap<String, ParsedMapSummary> {
    let mut maps = BTreeMap::new();
    let maps_dir = maps_dir_path(manifest, root);
    // Match `LoadedProject::entry_map` verbatim: do NOT trim or filter empty
    // strings here, otherwise `"entryMap": " Hometown "` or `""` passes
    // `dotzuki check --strict` while failing to boot at runtime.
    let entry_map = manifest.game.as_ref().and_then(|g| g.entry_map.as_deref());
    if !maps_dir.is_dir() {
        if let Some(entry) = entry_map {
            diags.push(format!(
                "game.entryMap '{}' does not match any map with map.tmx.json under {}",
                entry,
                maps_dir.display()
            ));
        }
        return maps;
    }

    let Ok(entries) = fs::read_dir(&maps_dir) else {
        return maps;
    };
    let mut map_dirs: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_dir())
        .collect();
    map_dirs.sort();

    for dir in map_dirs {
        let Some(map_id) = dir.file_name().and_then(|s| s.to_str()).map(str::to_string) else {
            continue;
        };
        let tmx_path = dir.join("map.tmx.json");
        if !tmx_path.is_file() {
            // Backdrop-only reference maps (`source.png` without `map.tmx.json` yet) are legal
            // in the editor until traced/authored unless `entryMap` points at them.
            continue;
        }
        let tmx_text = match fs::read_to_string(&tmx_path) {
            Ok(t) => t,
            Err(e) => {
                diags.push(format!(
                    "map '{}': failed to read {}: {e}",
                    map_id,
                    tmx_path.display()
                ));
                continue;
            }
        };
        let tmx = match dotzuki_runner::parse_tmx(&tmx_text) {
            Ok(t) => t,
            Err(e) => {
                diags.push(format!(
                    "map '{}': invalid TMX schema in {}: {e}",
                    map_id,
                    tmx_path.display()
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
                tmx_path.display(),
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
                tmx_path.display(),
                tile_w,
                tile_h
            ));
        } else if tile_w != tile_h {
            diags.push(format!(
                "map '{}' ({}): non-square tile dimensions ({}x{}); runtime renderer requires tilewidth == tileheight",
                map_id,
                tmx_path.display(),
                tile_w,
                tile_h
            ));
        }

        // Validate required runtime `tileset.png` for every authored TMX map
        // (backdrop-only directories without `map.tmx.json` were already skipped above).
        let tileset_path = dir.join("tileset.png");
        if !tileset_path.is_file() {
            diags.push(format!(
                "map '{}': missing required tileset {}",
                map_id,
                tileset_path.display()
            ));
        } else if tile_w > 0 && tile_h > 0 {
            match fs::read(&tileset_path) {
                Ok(png_bytes) => {
                    if let Err(e) =
                        dotzuki_runner::PngTileset::from_png_bytes(&png_bytes, tile_w, tile_h)
                    {
                        diags.push(format!(
                            "map '{}' ({}): invalid tileset.png: {e:#}",
                            map_id,
                            tileset_path.display()
                        ));
                    }
                }
                Err(e) => {
                    diags.push(format!(
                        "map '{}' ({}): failed to read tileset.png: {e}",
                        map_id,
                        tileset_path.display()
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

        // Load `objects.json` (or legacy `map.json`).
        let sidecar_path = [OBJECTS_SIDECAR, LEGACY_SIDECAR]
            .into_iter()
            .map(|name| dir.join(name))
            .find(|p| p.is_file());
        let objects = if let Some(ref sp) = sidecar_path {
            match fs::read_to_string(sp)
                .and_then(|t| serde_json::from_str::<MapObjects>(&t).map_err(std::io::Error::other))
            {
                Ok(obj) => obj,
                Err(e) => {
                    diags.push(format!(
                        "map '{}': failed to parse {}: {e}",
                        map_id,
                        sp.display()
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
                objects_path: sidecar_path,
            },
        );
    }

    // Validate `game.entryMap` whenever explicitly declared — including when
    // `maps` is empty because every directory under `maps_dir` is backdrop-only
    // (`source.png` without `map.tmx.json`).
    if let Some(entry_map) = entry_map {
        if !maps.contains_key(entry_map) {
            diags.push(format!(
                "game.entryMap '{}' does not match any map with map.tmx.json under {}",
                entry_map,
                maps_dir.display()
            ));
        }
    }

    let gfx_dir = gfx_dir_path(manifest, root);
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

    // Cross-map validation pass (warps, encounter zones, NPC sprites).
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
            // Match runtime warp semantics (`!w.dest_map.is_empty()` and exact
            // `enter_map(&dest_map, ...)` lookup without trimming whitespace).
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
                let candidates = dotzuki_runner::game::walk_sheet_candidates(gfx_rel, sprite);
                let found =
                    !candidates.is_empty() && candidates.iter().any(|rel| root.join(rel).is_file());
                if !found {
                    let expected = candidates
                        .first()
                        .map(|c| root.join(c))
                        .unwrap_or_else(|| gfx_dir.join(sprite));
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

/// Discover known runtime audio track IDs under `<dataRoot>/audio/`:
/// 1. `TrackDef` JSON files (keyed solely by their declared `"id"` property,
///    excluding `loops.json` and `*.meta.json` loop-point metadata sidecars);
/// 2. Modern audio files (`.wav`, `.ogg`, `.flac`, `.mp3`) keyed solely by
///    their extension-stripped `audio/`-relative POSIX path (e.g. `music/town`).
fn discover_audio_tracks(
    manifest: &Manifest,
    root: &Path,
    diags: &mut Vec<String>,
) -> (bool, HashSet<String>) {
    let audio_rel = manifest.audio_dir_rel();
    let audio_dir = resolve_rel_path(root, &manifest.data_root, audio_rel);
    let mut ids = HashSet::new();
    if !audio_dir.is_dir() {
        return (false, ids);
    }

    let mut chiptune_ids = HashSet::new();
    let mut modern_ids = HashSet::new();
    let mut chiptune_failed = false;

    fn walk_audio(
        base: &Path,
        dir: &Path,
        chiptune_ids: &mut HashSet<String>,
        modern_ids: &mut HashSet<String>,
        chiptune_failed: &mut bool,
        diags: &mut Vec<String>,
    ) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        paths.sort();
        for p in paths {
            if p.is_dir() {
                walk_audio(base, &p, chiptune_ids, modern_ids, chiptune_failed, diags);
            } else if p.is_file() {
                let Ok(rel) = p.strip_prefix(base) else {
                    continue;
                };
                let posix = rel
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy())
                    .collect::<Vec<_>>()
                    .join("/");
                match dotzuki_runner::audio::classify_audio_asset_path(&posix) {
                    dotzuki_runner::audio::AudioAssetKind::ChiptuneJson => match fs::read(&p) {
                        Ok(bytes) => match dotzuki_runner::audio::parse_chiptune_track_id(&bytes) {
                            Ok(id) => {
                                chiptune_ids.insert(id);
                            }
                            Err(err) => {
                                *chiptune_failed = true;
                                diags.push(format!(
                                    "audio track '{posix}': invalid chiptune TrackDef JSON ({err})"
                                ));
                            }
                        },
                        Err(err) => {
                            *chiptune_failed = true;
                            diags.push(format!(
                                "audio track '{posix}': failed to read chiptune JSON ({err})"
                            ));
                        }
                    },
                    dotzuki_runner::audio::AudioAssetKind::ModernTrack { track_id, .. } => {
                        modern_ids.insert(track_id);
                    }
                    dotzuki_runner::audio::AudioAssetKind::Reserved
                    | dotzuki_runner::audio::AudioAssetKind::Other => {}
                }
            }
        }
    }

    walk_audio(
        &audio_dir,
        &audio_dir,
        &mut chiptune_ids,
        &mut modern_ids,
        &mut chiptune_failed,
        diags,
    );
    // Match `RunnerAudio::load_library`: a single invalid chiptune JSON file
    // aborts loading the entire chiptune library while modern file tracks still load.
    if !chiptune_failed {
        ids.extend(chiptune_ids);
    }
    ids.extend(modern_ids);
    (true, ids)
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
    root: &Path,
    scenes: &[GameScene],
    tables: &LoadedTableIndex,
    maps: &BTreeMap<String, ParsedMapSummary>,
    strict: bool,
    diags: &mut Vec<String>,
    warnings: &mut Vec<String>,
) {
    let (audio_dir_exists, audio_tracks) = discover_audio_tracks(manifest, root, diags);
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
        // Check `@trigger(map = "...")` against known maps when the project has maps on disk.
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
                        // Audio is optional unless an audio library exists on disk with tracks or `--strict`.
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
/// (resolving relative `@import "..."` directives and cross-file `@trigger`
/// route conflicts in memory before writing to disk).
pub fn check_scene_in_project(
    root: &Path,
    manifest: &Manifest,
    target_abs: &Path,
    content: &str,
) -> Vec<String> {
    let canon_root = fs::canonicalize(root).ok();
    let mut target_key = to_project_rel_posix(root, canon_root.as_deref(), target_abs);
    let dirs = manifest.dsl_dirs(root);
    let target_norm = fs::canonicalize(target_abs).unwrap_or_else(|_| target_abs.to_path_buf());
    let mut baseline_files: Vec<(String, String, String)> = Vec::new();
    let mut proposed_files: Vec<(String, String, String)> = Vec::new();
    let mut seen_paths = HashSet::new();
    let mut replaced = false;

    for dir in &dirs {
        if !dir.is_dir() {
            continue;
        }
        for (ext, file_path) in discover_dsl_files(dir) {
            let p = Path::new(&file_path);
            let rel_key = to_project_rel_posix(root, canon_root.as_deref(), p);
            if !seen_paths.insert(rel_key.clone()) {
                continue;
            }
            let p_norm = fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
            if p == target_abs || p_norm == target_norm {
                target_key = rel_key.clone();
                if let Ok(existing) = fs::read_to_string(&file_path) {
                    baseline_files.push((ext, rel_key.clone(), existing));
                }
                proposed_files.push(("scene".to_string(), rel_key, content.to_string()));
                replaced = true;
            } else if let Ok(existing) = fs::read_to_string(&file_path) {
                baseline_files.push((ext.clone(), rel_key.clone(), existing.clone()));
                proposed_files.push((ext, rel_key, existing));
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
        return vec![format!(
            "{}: expected a `game_scene` document",
            target_abs
                .strip_prefix(root)
                .unwrap_or(target_abs)
                .display()
        )];
    }
    Vec::new()
}

/// Validate the manifest's `battle` section against the data activity's table
/// definitions and the rules file. Empty when there is no battle section (or
/// the section is valid).
fn battle_diagnostics(manifest: &Manifest, root: &Path) -> Vec<String> {
    let Some(battle) = &manifest.battle else {
        return Vec::new();
    };
    let mut diags = Vec::new();

    // Referenced table ids must exist in the data activity.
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

    // The mapped stat fields must exist in the combatant table schemas.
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
        // The combatant resource field.
        if let Some(resource) = &battle.resource {
            require_field(
                &mut diags,
                "battle.resource",
                resource.as_str(),
                table,
                what,
            );
        }
        // The combatant skill-list field.
        let skills_field = battle
            .skills
            .as_ref()
            .map(|s| s.field.as_str())
            .unwrap_or(dotzuki_runner::manifest::DEFAULT_SKILLS_FIELD);
        if battle.skills.is_some() {
            require_field(&mut diags, "battle.skills.field", skills_field, table, what);
        }
    }

    // The skill-record fields must exist in the skills table schema.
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

    // The item fields must exist in the items table schema when configured.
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

    // The encounters table schema must declare the `enemies` list field
    // (encounter records are `{ id, name, enemies[], trainer, money }`).
    if let Some(table) = &encounters {
        require_field(
            &mut diags,
            "battle.encounters",
            "enemies",
            table,
            "encounters",
        );
    }

    // The rules file, when the manifest names one explicitly, must exist on
    // disk — a missing file would silently leave battles with an empty type
    // chart at runtime. Whenever the file exists, it must parse as a Ruleset
    // AND compile against the closed vocabulary (unknown events/ops/stat/
    // type/resource/status names in hooks are load-time errors, never
    // mid-battle). An absent default file (battle.rules unset) is legal: such
    // projects run without a type chart.
    let rules_rel = battle.rules.as_deref().unwrap_or(DEFAULT_RULES_FILE);
    let rules_path = root.join(rules_rel.strip_prefix("./").unwrap_or(rules_rel));
    if rules_path.is_file() {
        match fs::read_to_string(&rules_path) {
            Ok(text) => {
                for d in dotzuki_runner::validate_ruleset(&text) {
                    diags.push(format!("battle.rules '{}': {d}", rules_path.display()));
                }
            }
            Err(e) => diags.push(format!("failed to read {}: {e}", rules_path.display())),
        }
    } else if battle.rules.is_some() {
        diags.push(format!(
            "battle.rules '{}' not found — battles would run with an empty type chart",
            rules_path.display()
        ));
    }

    diags
}

/// Resolve a referenced table id to its definition, recording a diagnostic
/// when the id names no declared data table.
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

/// Record a diagnostic when `field` is not declared in the table schema.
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
    use std::sync::atomic::{AtomicU32, Ordering};

    static NEXT_ID: AtomicU32 = AtomicU32::new(0);

    /// Unique temp directory, removed on drop.
    struct TestDir(std::path::PathBuf);

    impl TestDir {
        fn new(test: &str) -> Self {
            let id = NEXT_ID.fetch_add(1, Ordering::SeqCst);
            let dir = std::env::temp_dir().join(format!(
                "dotzuki-cli-check-{test}-{}-{id}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            TestDir(dir)
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    // Mirrors the editor's real manifest shape: field entries are objects
    // with `key`/`type` (string fields are also accepted for hand-grown
    // projects — covered by the runner's manifest unit tests).
    const TABLES: &str = r#"[
        { "id": "heroes", "dir": "heroes",
          "fields": [ {"key": "name", "type": "string", "required": true}, {"key": "hp", "type": "number"},
                      {"key": "atk", "type": "number"}, {"key": "def", "type": "number"},
                      {"key": "spd", "type": "number"}, {"key": "mp", "type": "number"},
                      {"key": "skills", "type": "array"} ] },
        { "id": "monsters", "dir": "monsters",
          "fields": [ {"key": "name"}, {"key": "hp"}, {"key": "atk"}, {"key": "def"},
                      {"key": "spd"}, {"key": "mp"}, {"key": "skills"} ] },
        { "id": "spells", "dir": "spells",
          "fields": ["name", "type", "power", "mpCost"] },
        { "id": "items", "dir": "items",
          "fields": ["name", "healHp", "effect"] },
        { "id": "encounters", "dir": "encounters",
          "fields": ["name", "enemies", "trainer", "money"] }
    ]"#;

    /// Write a project with a data activity (`TABLES`) and a battle section
    /// assembled from the given JSON fragments.
    fn write_project(
        test: &str,
        battle: serde_json::Value,
        rules_ron: Option<&str>,
    ) -> (TestDir, Manifest) {
        let tmp = TestDir::new(test);
        let root = tmp.0.join("proj");
        fs::create_dir_all(&root).unwrap();
        let manifest = serde_json::json!({
            "name": "proj",
            "dataRoot": "./data",
            "gfxRoot": "./gfx",
            "activities": [
                { "id": "maps", "type": "map", "config": { "mapsDir": "maps" } },
                { "id": "story", "type": "story", "config": { "scenesDir": "maps" } },
                { "id": "data", "type": "data", "config": { "tables": serde_json::from_str::<serde_json::Value>(TABLES).unwrap() } }
            ],
            "battle": battle,
        });
        fs::write(
            root.join(".dotzuki-editor.json"),
            serde_json::to_string_pretty(&manifest).unwrap(),
        )
        .unwrap();
        if let Some(ron) = rules_ron {
            fs::create_dir_all(root.join("data")).unwrap();
            fs::write(root.join("data/rules.ron"), ron).unwrap();
        }
        let parsed: Manifest = serde_json::from_value(manifest).unwrap();
        (tmp, parsed)
    }

    fn valid_battle() -> serde_json::Value {
        serde_json::json!({
            "party": { "table": "heroes" },
            "enemies": { "table": "monsters" },
            "encounters": { "table": "encounters" },
            "skills": { "table": "spells" },
            "items": { "table": "items", "healField": "healHp" },
            "stats": { "hp": "hp", "attack": "atk", "defense": "def", "speed": "spd" },
            "resource": "mp",
        })
    }

    #[test]
    fn valid_battle_section_passes() {
        let (tmp, manifest) = write_project(
            "valid",
            valid_battle(),
            Some("Ruleset(types: [\"fire\"], type_chart: [])"),
        );
        let diags = battle_diagnostics(&manifest, &tmp.0.join("proj"));
        assert!(diags.is_empty(), "{diags:?}");
    }

    #[test]
    fn no_battle_section_is_not_checked() {
        let tmp = TestDir::new("none");
        let manifest: Manifest = serde_json::from_value(serde_json::json!({
            "name": "proj",
            "dataRoot": "./data",
        }))
        .unwrap();
        assert!(battle_diagnostics(&manifest, tmp.0.as_path()).is_empty());
    }

    #[test]
    fn unknown_table_id_is_a_diagnostic() {
        let mut battle = valid_battle();
        battle["enemies"] = serde_json::json!({ "table": "beasts" });
        let (tmp, manifest) = write_project("badtable", battle, None);
        let diags = battle_diagnostics(&manifest, &tmp.0.join("proj"));
        assert!(
            diags
                .iter()
                .any(|d| d.contains("beasts") && d.contains("battle.enemies.table")),
            "{diags:?}"
        );
    }

    #[test]
    fn unknown_stat_field_is_a_diagnostic() {
        let mut battle = valid_battle();
        battle["stats"] = serde_json::json!({ "attack": "attack" }); // tables declare "atk"
        let (tmp, manifest) = write_project("badstat", battle, None);
        let diags = battle_diagnostics(&manifest, &tmp.0.join("proj"));
        assert!(
            diags
                .iter()
                .any(|d| d.contains("battle.stats.attack") && d.contains("attack")),
            "{diags:?}"
        );
    }

    #[test]
    fn unknown_skill_cost_field_is_a_diagnostic() {
        let mut battle = valid_battle();
        battle["skills"] = serde_json::json!({ "table": "spells", "costField": "cost" });
        let (tmp, manifest) = write_project("badcost", battle, None);
        let diags = battle_diagnostics(&manifest, &tmp.0.join("proj"));
        assert!(
            diags
                .iter()
                .any(|d| d.contains("battle.skills.costField") && d.contains("cost")),
            "{diags:?}"
        );
    }

    #[test]
    fn valid_items_block_passes() {
        let mut battle = valid_battle();
        battle["items"] = serde_json::json!({ "table": "items", "healField": "healHp", "starting": { "potion": 3 } });
        let (tmp, manifest) = write_project("gooditems", battle, None);
        let diags = battle_diagnostics(&manifest, &tmp.0.join("proj"));
        assert!(diags.is_empty(), "{diags:?}");
    }

    #[test]
    fn unknown_items_table_is_a_diagnostic() {
        let mut battle = valid_battle();
        battle["items"] = serde_json::json!({ "table": "goods" });
        let (tmp, manifest) = write_project("baditemtable", battle, None);
        let diags = battle_diagnostics(&manifest, &tmp.0.join("proj"));
        assert!(
            diags
                .iter()
                .any(|d| d.contains("goods") && d.contains("battle.items.table")),
            "{diags:?}"
        );
    }

    #[test]
    fn unknown_items_heal_field_is_a_diagnostic() {
        let mut battle = valid_battle();
        battle["items"] = serde_json::json!({ "table": "items", "healField": "healAmount" });
        let (tmp, manifest) = write_project("badhealfield", battle, None);
        let diags = battle_diagnostics(&manifest, &tmp.0.join("proj"));
        assert!(
            diags
                .iter()
                .any(|d| d.contains("battle.items.healField") && d.contains("healAmount")),
            "{diags:?}"
        );
    }

    #[test]
    fn valid_encounters_block_passes() {
        let mut battle = valid_battle();
        battle["encounters"] = serde_json::json!({ "table": "encounters" });
        let (tmp, manifest) = write_project("goodencounters", battle, None);
        let diags = battle_diagnostics(&manifest, &tmp.0.join("proj"));
        assert!(diags.is_empty(), "{diags:?}");
    }

    #[test]
    fn unknown_encounters_table_is_a_diagnostic() {
        let mut battle = valid_battle();
        battle["encounters"] = serde_json::json!({ "table": "trainers" });
        let (tmp, manifest) = write_project("badenctable", battle, None);
        let diags = battle_diagnostics(&manifest, &tmp.0.join("proj"));
        assert!(
            diags
                .iter()
                .any(|d| d.contains("trainers") && d.contains("battle.encounters.table")),
            "{diags:?}"
        );
    }

    #[test]
    fn encounters_table_without_enemies_field_is_a_diagnostic() {
        // "monsters" exists but declares no `enemies` list field.
        let mut battle = valid_battle();
        battle["encounters"] = serde_json::json!({ "table": "monsters" });
        let (tmp, manifest) = write_project("badencfield", battle, None);
        let diags = battle_diagnostics(&manifest, &tmp.0.join("proj"));
        assert!(
            diags.iter().any(|d| d.contains("battle.encounters")
                && d.contains("enemies")
                && d.contains("monsters")),
            "{diags:?}"
        );
    }

    #[test]
    fn malformed_rules_ron_is_a_diagnostic() {
        let (tmp, manifest) = write_project("badron", valid_battle(), Some("Ruleset(types: ["));
        let diags = battle_diagnostics(&manifest, &tmp.0.join("proj"));
        assert!(
            diags
                .iter()
                .any(|d| d.contains("battle.rules") && d.contains("rules.ron")),
            "{diags:?}"
        );
    }

    #[test]
    fn declared_missing_rules_path_is_a_diagnostic() {
        let mut battle = valid_battle();
        battle["rules"] = serde_json::json!("data/typo.ron");
        let (tmp, manifest) = write_project("missingrules", battle, None);
        let diags = battle_diagnostics(&manifest, &tmp.0.join("proj"));
        assert!(
            diags
                .iter()
                .any(|d| d.contains("battle.rules") && d.contains("typo.ron")),
            "{diags:?}"
        );
    }

    #[test]
    fn undeclared_rules_with_missing_default_file_passes() {
        let (tmp, manifest) = write_project("nodefault", valid_battle(), None);
        let diags = battle_diagnostics(&manifest, &tmp.0.join("proj"));
        assert!(diags.is_empty(), "{diags:?}");
    }

    #[test]
    fn declared_existing_rules_path_validates_content() {
        let mut battle = valid_battle();
        battle["rules"] = serde_json::json!("data/rules.ron");
        let (tmp, manifest) = write_project("declaredbad", battle, Some("Ruleset(types: ["));
        let diags = battle_diagnostics(&manifest, &tmp.0.join("proj"));
        assert!(
            diags
                .iter()
                .any(|d| d.contains("battle.rules") && d.contains("rules.ron")),
            "{diags:?}"
        );
    }

    #[test]
    fn valid_hooks_pass() {
        let ron = r#"Ruleset(
            stats: ["hp", "attack", "defense", "speed"],
            resources: ["mp"],
            effects: [
                Effect(id: "venom-sting", kind: Move, power: 15, hooks: [
                    Hook(on: "DamagingHit", chance: [30, 100], do: [
                        InflictStatus(status: "poison", target: Target),
                    ]),
                ]),
                Effect(id: "poison", kind: Status, hooks: [
                    Hook(on: "Residual", do: [
                        DamageFraction(num: 1, den: 8, of: MaxHp, target: Target),
                    ]),
                ]),
            ],
        )"#;
        let (tmp, manifest) = write_project("goodhooks", valid_battle(), Some(ron));
        let diags = battle_diagnostics(&manifest, &tmp.0.join("proj"));
        assert!(diags.is_empty(), "{diags:?}");
    }

    #[test]
    fn unknown_hook_names_are_diagnostics() {
        let (tmp, manifest) = write_project(
            "badstatname",
            valid_battle(),
            Some(
                r#"Ruleset(
                    stats: ["attack"],
                    effects: [Effect(id: "x", kind: Move, hooks: [
                        Hook(on: "DamagingHit", do: [Boost(stat: "speed", stages: 1, target: Source)]),
                    ])],
                )"#,
            ),
        );
        let diags = battle_diagnostics(&manifest, &tmp.0.join("proj"));
        assert!(
            diags
                .iter()
                .any(|d| d.contains("battle.rules") && d.contains("speed")),
            "{diags:?}"
        );

        let (tmp, manifest) = write_project(
            "badevent",
            valid_battle(),
            Some(r#"Ruleset(effects: [Effect(id: "x", kind: Move, hooks: [Hook(on: "OnHit")])])"#),
        );
        let diags = battle_diagnostics(&manifest, &tmp.0.join("proj"));
        assert!(
            diags
                .iter()
                .any(|d| d.contains("battle.rules") && d.contains("OnHit")),
            "{diags:?}"
        );

        let (tmp, manifest) = write_project(
            "badtype",
            valid_battle(),
            Some(
                r#"Ruleset(types: ["fire"], type_chart: [(atk: "fire", def: "grass", mult: [2, 1])])"#,
            ),
        );
        let diags = battle_diagnostics(&manifest, &tmp.0.join("proj"));
        assert!(
            diags
                .iter()
                .any(|d| d.contains("battle.rules") && d.contains("grass")),
            "{diags:?}"
        );
    }

    // ── Deep check 2.0 tests ────────────────────────────────────────────────

    #[test]
    fn deep_check_validates_record_schema_and_foreign_keys() {
        let mut battle = valid_battle();
        battle["party"]["starting"] = serde_json::json!(["aria", "ghost_hero"]);
        battle["items"]["starting"] = serde_json::json!({ "missing_potion": 1 });
        let (tmp, _) = write_project("deep-fk", battle, None);
        let root = tmp.0.join("proj");

        for d in ["heroes", "monsters", "spells", "items", "encounters"] {
            fs::create_dir_all(root.join("data").join(d)).unwrap();
        }
        // Aria is missing required `name` and has string `hp` instead of number,
        // plus references nonexistent skill `meteor`.
        fs::write(
            root.join("data/heroes/aria.json"),
            r#"{ "id": "aria", "hp": "not-a-number", "skills": ["meteor"] }"#,
        )
        .unwrap();
        // Encounter references nonexistent enemy `dragon`.
        fs::write(
            root.join("data/encounters/pack.json"),
            r#"{ "id": "pack", "name": "Pack", "enemies": ["dragon"] }"#,
        )
        .unwrap();

        let diags = diagnose(&root).unwrap();
        let all: Vec<&String> = diags.all().collect();
        assert!(
            all.iter()
                .any(|d| d.contains("missing required field 'name'")),
            "{all:?}"
        );
        assert!(
            all.iter()
                .any(|d| d.contains("field 'hp' expected type 'number'")),
            "{all:?}"
        );
        assert!(
            all.iter()
                .any(|d| d.contains("nonexistent skill id 'meteor'")),
            "{all:?}"
        );
        assert!(
            all.iter()
                .any(|d| d.contains("nonexistent enemy id 'dragon'")),
            "{all:?}"
        );
        assert!(
            all.iter()
                .any(|d| d.contains("battle.party.starting") && d.contains("ghost_hero")),
            "{all:?}"
        );
        assert!(
            all.iter()
                .any(|d| d.contains("battle.items.starting") && d.contains("missing_potion")),
            "{all:?}"
        );

        // Explicit `"id": null` and fractional values on `"int"` / `"integer"`
        // schema fields MUST be rejected!
        let int_schema = RichTableSchema {
            id: "stats_test".into(),
            dir: "heroes".into(),
            id_field: "id".into(),
            fields: vec![
                RichFieldSchema {
                    key: "id".into(),
                    field_type: Some("string".into()),
                    required: true,
                    options: vec![],
                },
                RichFieldSchema {
                    key: "level".into(),
                    field_type: Some("int".into()),
                    required: true,
                    options: vec![],
                },
            ],
        };
        let mut rec_errs = Vec::new();
        let mut rec_warns = Vec::new();
        validate_record_value(
            &int_schema,
            "hero1",
            &serde_json::json!({ "id": null, "level": 1.5 }),
            &mut rec_errs,
            &mut rec_warns,
        );
        assert!(
            rec_errs
                .iter()
                .any(|e| e.contains("required field 'id' cannot be null")),
            "explicit null id must fail validation: {rec_errs:?}"
        );
        assert!(
            rec_errs
                .iter()
                .any(|e| e.contains("field 'level' expected type 'int', got fractional number")),
            "fractional number on int field must fail validation: {rec_errs:?}"
        );

        // Whereas omitted `"id"` (filename fallback) + integral `"level": 3` passes cleanly:
        rec_errs.clear();
        validate_record_value(
            &int_schema,
            "hero2",
            &serde_json::json!({ "level": 3 }),
            &mut rec_errs,
            &mut rec_warns,
        );
        assert!(
            rec_errs.is_empty(),
            "omitted id + integral int field must pass: {rec_errs:?}"
        );
    }

    #[test]
    fn deep_check_validates_maps_warps_collision_encounters_and_sprites() {
        let (tmp, _) = write_project("deep-maps", valid_battle(), None);
        let root = tmp.0.join("proj");
        fs::create_dir_all(root.join("data/monsters")).unwrap();
        fs::write(
            root.join("data/monsters/slime.json"),
            r#"{"id":"slime","name":"Slime","hp":10}"#,
        )
        .unwrap();

        fs::create_dir_all(root.join("data/maps/Town")).unwrap();
        fs::create_dir_all(root.join("data/maps/Cave")).unwrap();
        let town_tmx = serde_json::json!({
            "width": 4, "height": 4, "tilewidth": 16, "tileheight": 16,
            "layers": [
                { "name": "ground", "width": 4, "height": 4, "data": vec![1; 16] },
                { "name": "collision", "width": 4, "height": 4, "data": vec![0; 16] }
            ],
            "tilesets": [
                { "firstgid": 1, "name": "tileset", "tilewidth": 16, "tileheight": 16, "tilecount": 1 }
            ]
        });
        // Cave has a solid tile at (1, 1) (index 5).
        let mut cave_col = vec![0; 16];
        cave_col[5] = 1;
        let cave_tmx = serde_json::json!({
            "width": 4, "height": 4, "tilewidth": 16, "tileheight": 16,
            "layers": [
                { "name": "ground", "width": 4, "height": 4, "data": vec![1; 16] },
                { "name": "collision", "width": 4, "height": 4, "data": cave_col }
            ],
            "tilesets": [
                { "firstgid": 1, "name": "tileset", "tilewidth": 16, "tileheight": 16, "tilecount": 1 }
            ]
        });
        fs::write(
            root.join("data/maps/Town/map.tmx.json"),
            serde_json::to_string(&town_tmx).unwrap(),
        )
        .unwrap();
        // Write a valid 16×16 PNG tileset for Town, leave Cave missing `tileset.png`,
        // and create BadTiles with a corrupt `tileset.png`!
        let mut valid_png = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut valid_png, 16, 16);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut writer = enc.write_header().unwrap();
            writer.write_image_data(&[0x40u8; 16 * 16 * 4]).unwrap();
        }
        fs::write(root.join("data/maps/Town/tileset.png"), &valid_png).unwrap();
        fs::write(
            root.join("data/maps/Cave/map.tmx.json"),
            serde_json::to_string(&cave_tmx).unwrap(),
        )
        .unwrap();
        fs::create_dir_all(root.join("data/maps/BadTiles")).unwrap();
        fs::write(
            root.join("data/maps/BadTiles/map.tmx.json"),
            serde_json::to_string(&town_tmx).unwrap(),
        )
        .unwrap();
        fs::write(
            root.join("data/maps/BadTiles/tileset.png"),
            b"corrupt-not-a-png",
        )
        .unwrap();

        let town_objects = serde_json::json!({
            "npcs": [
                { "id": 1, "name": "Elder", "x": 1, "y": 1, "sprite": "overworld/elder/sheet.png" }
            ],
            "warps": [
                { "x": 0, "y": 0, "dest_map": "Nowhere", "dest_x": 0, "dest_y": 0 },
                { "x": 1, "y": 0, "dest_map": "Cave", "dest_x": 9, "dest_y": 9 },
                { "x": 2, "y": 0, "dest_map": "Cave", "dest_x": 1, "dest_y": 1 }
            ],
            "encounters": {
                "rate": 25,
                "zones": [
                    { "x": 0, "y": 0, "w": 2, "h": 2, "table": [{ "id": "unicorn", "weight": 10 }] }
                ]
            }
        });
        fs::write(
            root.join("data/maps/Town/objects.json"),
            serde_json::to_string(&town_objects).unwrap(),
        )
        .unwrap();

        let diags = diagnose(&root).unwrap();
        let all: Vec<&String> = diags.all().collect();
        assert!(
            all.iter()
                .any(|d| d.contains("targets nonexistent map 'Nowhere'")),
            "{all:?}"
        );
        assert!(
            all.iter().any(|d| d.contains("outside destination bounds")),
            "{all:?}"
        );
        assert!(
            all.iter().any(|d| d.contains("blocked by collision")),
            "{all:?}"
        );
        assert!(
            all.iter()
                .any(|d| d.contains("missing sprite 'overworld/elder/sheet.png'")),
            "{all:?}"
        );
        assert!(
            all.iter()
                .any(|d| d.contains("unknown enemy/encounter id 'unicorn'")),
            "{all:?}"
        );
        assert!(
            !all.iter()
                .any(|d| d.contains("map 'Town'") && d.contains("tileset")),
            "valid 16x16 Town/tileset.png must pass: {all:?}"
        );
        assert!(
            all.iter()
                .any(|d| d.contains("map 'Cave': missing required tileset")),
            "missing Cave/tileset.png must fail check: {all:?}"
        );
        assert!(
            all.iter()
                .any(|d| d.contains("map 'BadTiles'") && d.contains("invalid tileset.png")),
            "corrupt BadTiles/tileset.png must fail check: {all:?}"
        );
    }

    #[test]
    fn deep_check_scans_scene_ast_calls() {
        let (tmp, _) = write_project("deep-scenes", valid_battle(), None);
        let root = tmp.0.join("proj");
        for (dir, file, body) in [
            ("monsters", "slime.json", r#"{"id":"slime","name":"Slime"}"#),
            (
                "items",
                "potion.json",
                r#"{"id":"potion","name":"Potion","healHp":20}"#,
            ),
            (
                "audio/music",
                "town.json",
                r#"{"id":"TownTheme","kind":"music","channels":[]}"#,
            ),
            (
                "audio/music",
                "loops.json",
                r#"{"id":"NestedLoopsTheme","kind":"music","channels":[]}"#,
            ),
            ("audio/music", "overworld.ogg", "OggS"),
            ("audio", "loops.json", r#"{"music/overworld": 1.5}"#),
        ] {
            let p = root.join("data").join(dir);
            fs::create_dir_all(&p).unwrap();
            fs::write(p.join(file), body).unwrap();
        }
        fs::create_dir_all(root.join("assets/scenes")).unwrap();
        fs::write(
            root.join("assets/scenes/main.scene"),
            "game_scene Main {\n    @storyline(\"startBattle\") {\n        @speaker(\"Narrator\") { \"Custom battle wrapper\" }\n    }\n    @storylines {\n        startBattle(\"subroutine_not_an_enemy\")\n        result = game.startBattle(\"missing_boss\")\n        openShop([\"potion\", \"missing_sword\"])\n        @command(\"playMusic\", \"TownTheme\")\n        @command(\"playMusic\", \"music/overworld\")\n        @command(\"playMusic\", \"town\")\n        @command(\"playMusic\", \"overworld\")\n        @command(\"playMusic\", \"loops\")\n        @command(\"playSound\", \"MissingSfx\")\n    }\n}\n",
        )
        .unwrap();

        let diags = diagnose(&root).unwrap();
        let all: Vec<&String> = diags.all().collect();
        let combined = format!("{:?} {:?}", all, diags.warnings);
        assert!(
            !combined.contains("subroutine_not_an_enemy"),
            "calls to sibling @storyline(\"startBattle\") must not be checked as host startBattle: {combined}"
        );
        assert!(
            all.iter().any(|d| d.contains("missing_boss")),
            "startBattle missing enemy detected: {all:?}"
        );
        assert!(
            all.iter().any(|d| d.contains("missing_sword")),
            "openShop missing item detected: {all:?}"
        );
        assert!(
            !combined.contains("\"TownTheme\"") && !combined.contains("\"music/overworld\""),
            "valid runtime IDs TownTheme and music/overworld must pass: {combined}"
        );
        assert!(
            combined.contains("'town'"),
            "bare JSON filename stem 'town' (vs declared id 'TownTheme') must be flagged: {combined}"
        );
        assert!(
            combined.contains("'overworld'"),
            "bare OGG stem 'overworld' (vs 'music/overworld') must be flagged: {combined}"
        );
        assert!(
            combined.contains("'loops'"),
            "loops.json metadata file must never register as a playable track: {combined}"
        );
        let mut probe_diags = Vec::new();
        let (_, discovered_audio) = discover_audio_tracks(&diags.manifest, &root, &mut probe_diags);
        assert!(
            probe_diags.is_empty(),
            "valid tracks must emit no audio diags: {probe_diags:?}"
        );
        assert!(
            discovered_audio.contains("NestedLoopsTheme"),
            "nested data/audio/music/loops.json must still be discovered as a valid track: {discovered_audio:?}"
        );
        assert!(
            combined.contains("MissingSfx"),
            "playSound missing sfx detected: {combined}"
        );

        // Extensionless NPC sprite IDs resolved via `gfx/overworld/<id>.png`
        // (matching `RunnerGame`'s `walk_sheet_candidates`) must pass `dotzuki check`!
        let map_dir = root.join("data/maps/Town");
        fs::create_dir_all(&map_dir).unwrap();
        fs::write(
            map_dir.join("objects.json"),
            r#"{"npcs":[{"id":1,"name":"Guide","x":1,"y":1,"sprite":"guide"}]}"#,
        )
        .unwrap();
        let overworld_gfx = root.join("gfx/overworld");
        fs::create_dir_all(&overworld_gfx).unwrap();
        fs::write(overworld_gfx.join("guide.png"), b"\x89PNG").unwrap();
        let diags_with_npc = diagnose(&root).unwrap();
        assert!(
            !diags_with_npc
                .map_diags
                .iter()
                .any(|d| d.contains("missing sprite 'guide'")),
            "extensionless sprite 'guide' at gfx/overworld/guide.png must pass: {:?}",
            diags_with_npc.map_diags
        );

        // An invalid chiptune JSON file (missing required TrackDef fields or malformed JSON)
        // must be reported by `dotzuki check` and poison the chiptune library discovery
        // identically to `RunnerAudio::load_library` (while keeping modern file tracks).
        fs::write(
            root.join("data/audio/music/broken.json"),
            r#"{"id":"FakeTrack"}"#,
        )
        .unwrap();
        let poisoned = diagnose(&root).unwrap();
        let poisoned_all: Vec<&String> = poisoned.all().collect();
        assert!(
            poisoned_all
                .iter()
                .any(|d| d.contains("music/broken.json")
                    && d.contains("invalid chiptune TrackDef JSON")),
            "invalid TrackDef schema must emit diagnostic naming offending file: {poisoned_all:?}"
        );
        let mut poisoned_probe = Vec::new();
        let (_, poisoned_tracks) =
            discover_audio_tracks(&poisoned.manifest, &root, &mut poisoned_probe);
        assert!(!poisoned_probe.is_empty());
        assert!(
            !poisoned_tracks.contains("FakeTrack") && !poisoned_tracks.contains("TownTheme"),
            "poisoned chiptune library must not mark chiptune IDs as playable: {poisoned_tracks:?}"
        );
        assert!(
            poisoned_tracks.contains("music/overworld"),
            "modern OGG track must remain discoverable alongside chiptune error"
        );
        fs::remove_file(root.join("data/audio/music/broken.json")).unwrap();

        // An encounter zone with `x = 1, w = i32::MAX` must NOT overflow/panic in
        // `dotzuki check` and must emit a clear diagnostic instead.
        let town_tmx = serde_json::json!({
            "width": 4, "height": 4, "tilewidth": 16, "tileheight": 16,
            "layers": [
                { "name": "ground", "width": 4, "height": 4, "data": vec![1; 16] },
                { "name": "collision", "width": 4, "height": 4, "data": vec![0; 16] }
            ],
            "tilesets": [
                { "firstgid": 1, "name": "tileset", "tilewidth": 16, "tileheight": 16, "tilecount": 1 }
            ]
        });
        fs::write(
            map_dir.join("map.tmx.json"),
            serde_json::to_string(&town_tmx).unwrap(),
        )
        .unwrap();
        fs::write(
            map_dir.join("objects.json"),
            format!(
                r#"{{"npcs":[],"encounters":{{"rate":10,"zones":[{{"x":1,"y":0,"w":{},"h":2,"table":[{{"id":"slime","weight":1}}]}}]}}}}"#,
                i32::MAX
            ),
        )
        .unwrap();
        let overflow_diags = diagnose(&root).unwrap();
        assert!(
            overflow_diags
                .map_diags
                .iter()
                .any(|d| d.contains("overflows 32-bit tile coordinate bounds")),
            "x + w > i32::MAX encounter zone must emit overflow diagnostic without panicking: {:?}",
            overflow_diags.map_diags
        );

        // `warpTo` with fractional (`1.5`), negative (`-(2)` / `-1`), or `> 255` (`300`)
        // coordinates must fail static validation even on an in-bounds map!
        let large_tmx = serde_json::json!({
            "width": 400, "height": 400, "tilewidth": 16, "tileheight": 16,
            "layers": [
                { "name": "ground", "width": 400, "height": 400, "data": vec![1; 400 * 400] },
                { "name": "collision", "width": 400, "height": 400, "data": vec![0; 400 * 400] }
            ],
            "tilesets": [
                { "firstgid": 1, "name": "tileset", "tilewidth": 16, "tileheight": 16, "tilecount": 1 }
            ]
        });
        fs::write(
            map_dir.join("map.tmx.json"),
            serde_json::to_string(&large_tmx).unwrap(),
        )
        .unwrap();
        fs::write(map_dir.join("objects.json"), r#"{"npcs":[]}"#).unwrap();
        fs::write(
            root.join("assets/scenes/warp_bad.scene"),
            "game_scene WarpBad {\n  @storylines {\n    warpTo(\"Town\", 1.5, 2)\n    warpTo(\"Town\", -(2), 300)\n  }\n}\n",
        )
        .unwrap();
        let warp_diags = diagnose(&root).unwrap();
        let warp_all: Vec<&String> = warp_diags.all().collect();
        assert!(
            warp_all
                .iter()
                .any(|d| d.contains("warpTo x coordinate 1.5 must be an integer in 0..=255")),
            "fractional warpTo x must be rejected: {warp_all:?}"
        );
        assert!(
            warp_all
                .iter()
                .any(|d| d.contains("warpTo x coordinate -2 must be an integer in 0..=255")),
            "negative unary-op warpTo x must be rejected: {warp_all:?}"
        );
        assert!(
            warp_all
                .iter()
                .any(|d| d.contains("warpTo y coordinate 300 must be an integer in 0..=255")),
            "out-of-u8-range warpTo y must be rejected even on 400x400 map: {warp_all:?}"
        );

        // When `game.entryMap` is explicitly configured to a backdrop-only map
        // directory (`source.png` without `map.tmx.json`) and no playable maps
        // exist yet, `dotzuki check` MUST still report the missing `map.tmx.json`!
        let bd_tmp = TestDir::new("backdrop-only-entry-map");
        let bd_root = bd_tmp.0.join("proj");
        fs::create_dir_all(bd_root.join("data/maps/BackdropTown")).unwrap();
        fs::create_dir_all(bd_root.join("assets/scenes")).unwrap();
        fs::write(
            bd_root.join(".dotzuki-editor.json"),
            r#"{"name":"BackdropEntry","dataRoot":"./data","activities":[{"id":"maps","type":"map","enabled":true,"config":{"mapsDir":"maps"}}],"game":{"entryMap":"BackdropTown","scenesDir":"assets/scenes"}}"#,
        )
        .unwrap();
        fs::write(
            bd_root.join("data/maps/BackdropTown/source.png"),
            b"\x89PNG",
        )
        .unwrap();
        fs::write(
            bd_root.join("assets/scenes/main.scene"),
            "game_scene Main { @storylines {} }\n",
        )
        .unwrap();
        let bd_diags = diagnose(&bd_root).unwrap();
        assert!(
            bd_diags
                .map_diags
                .iter()
                .any(|d| d.contains("game.entryMap 'BackdropTown'")),
            "expected game.entryMap diagnostic when only backdrop source.png exists: {:?}",
            bd_diags.map_diags
        );

        // Combatant `learnset` skill references MUST be validated for both
        // array (`[{"level": 3, "skill": "..."}]`) and object (`{"4": ["..."]}`) formats!
        let ls_tmp = TestDir::new("learnset-fk-check");
        let ls_root = ls_tmp.0.join("proj");
        fs::create_dir_all(ls_root.join("data/heroes")).unwrap();
        fs::create_dir_all(ls_root.join("data/monsters")).unwrap();
        fs::create_dir_all(ls_root.join("data/spells")).unwrap();
        fs::create_dir_all(ls_root.join("assets/scenes")).unwrap();
        fs::write(
            ls_root.join(".dotzuki-editor.json"),
            r#"{"name":"LearnsetCheck","dataRoot":"./data","activities":[{"id":"data","type":"data","enabled":true,"config":{"tables":[{"id":"heroes","dir":"heroes","fields":[]},{"id":"monsters","dir":"monsters","fields":[]},{"id":"spells","dir":"spells","fields":[]}]}}],"game":{"scenesDir":"assets/scenes"},"battle":{"party":{"table":"heroes"},"enemies":{"table":"monsters"},"skills":{"table":"spells"}}}"#,
        )
        .unwrap();
        fs::write(
            ls_root.join("assets/scenes/main.scene"),
            "game_scene Main { @storyline(\"main\") { @say(\"\") { \"hi\" } } }\n",
        )
        .unwrap();
        fs::write(
            ls_root.join("data/spells/slash.json"),
            r#"{"id":"slash","name":"Slash","power":20}"#,
        )
        .unwrap();
        fs::write(
            ls_root.join("data/heroes/aria.json"),
            r#"{"id":"aria","name":"Aria","skills":["slash"],"learnset":[{"level":3,"skill":"ghost_move"}]}"#,
        )
        .unwrap();
        fs::write(
            ls_root.join("data/monsters/imp.json"),
            r#"{"id":"imp","name":"Imp","skills":["slash"],"learnset":{"4":["phantom_bolt"]}}"#,
        )
        .unwrap();
        let ls_diags = diagnose_with_options(&ls_root, true).unwrap();
        assert!(
            ls_diags
                .data_diags
                .iter()
                .any(|d| d.contains("ghost_move") && d.contains("aria")),
            "expected missing array-format learnset skill diagnostic, got: {:?}",
            ls_diags.data_diags
        );
        assert!(
            ls_diags
                .data_diags
                .iter()
                .any(|d| d.contains("phantom_bolt") && d.contains("imp")),
            "expected missing object-format learnset skill diagnostic, got: {:?}",
            ls_diags.data_diags
        );

        // Non-square tile dimensions (e.g. 16x8 with a matching 16x8 tileset.png)
        // must be rejected by `dotzuki check` because `RuntimeMap::check_square_tiles`
        // refuses to render non-square tiles at runtime!
        let ns_dir = tempfile::tempdir().unwrap();
        let ns_root = ns_dir.path();
        fs::create_dir_all(ns_root.join("data/maps/RectMap")).unwrap();
        fs::create_dir_all(ns_root.join("assets/scenes")).unwrap();
        fs::write(
            ns_root.join(".dotzuki-editor.json"),
            r#"{"name":"NonSquareCheck","dataRoot":"./data","activities":[{"id":"maps","type":"map","enabled":true,"config":{"mapsDir":"maps"}}],"game":{"entryMap":"RectMap","scenesDir":"assets/scenes"}}"#,
        )
        .unwrap();
        fs::write(
            ns_root.join("assets/scenes/main.scene"),
            "game_scene Main { @storyline(\"main\") { @say(\"\") { \"hi\" } } }\n",
        )
        .unwrap();
        fs::write(
            ns_root.join("data/maps/RectMap/map.tmx.json"),
            r#"{"width":2,"height":2,"tilewidth":16,"tileheight":8,"layers":[{"name":"Ground","type":"tilelayer","width":2,"height":2,"data":[1,1,1,1]}],"tilesets":[{"firstgid":1,"name":"tileset","tilewidth":16,"tileheight":8,"tilecount":1}]}"#,
        )
        .unwrap();
        let mut png_bytes = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut png_bytes, 16, 8);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut writer = enc.write_header().unwrap();
            writer.write_image_data(&vec![255u8; 16 * 8 * 4]).unwrap();
        }
        fs::write(ns_root.join("data/maps/RectMap/tileset.png"), png_bytes).unwrap();
        let ns_diags = diagnose_with_options(ns_root, false).unwrap();
        assert!(
            ns_diags
                .map_diags
                .iter()
                .any(|d| d.contains("RectMap") && d.contains("16x8") && d.contains("non-square")),
            "expected non-square tile dimension diagnostic, got: {:?}",
            ns_diags.map_diags
        );

        // Layers missing `data`, missing `width`/`height`, or carrying a non-array
        // `data` value must also fail `dotzuki check` against the runtime TMX schema!
        for (case_name, bad_tmx) in [
            (
                "missing-data",
                r#"{"width":2,"height":2,"tilewidth":16,"tileheight":16,"layers":[{"name":"Ground","width":2,"height":2}],"tilesets":[{"firstgid":1,"name":"tileset","tilewidth":16,"tileheight":16,"tilecount":1}]}"#,
            ),
            (
                "string-data",
                r#"{"width":2,"height":2,"tilewidth":16,"tileheight":16,"layers":[{"name":"Ground","width":2,"height":2,"data":"not-an-array"}],"tilesets":[{"firstgid":1,"name":"tileset","tilewidth":16,"tileheight":16,"tilecount":1}]}"#,
            ),
            (
                "missing-layer-dims",
                r#"{"width":2,"height":2,"tilewidth":16,"tileheight":16,"layers":[{"name":"Ground","data":[1,1,1,1]}],"tilesets":[{"firstgid":1,"name":"tileset","tilewidth":16,"tileheight":16,"tilecount":1}]}"#,
            ),
        ] {
            let bad_dir = tempfile::tempdir().unwrap();
            let bad_root = bad_dir.path();
            fs::create_dir_all(bad_root.join("data/maps/BrokenLayer")).unwrap();
            fs::create_dir_all(bad_root.join("assets/scenes")).unwrap();
            fs::write(
                bad_root.join(".dotzuki-editor.json"),
                r#"{"name":"SchemaCheck","dataRoot":"./data","activities":[{"id":"maps","type":"map","enabled":true,"config":{"mapsDir":"maps"}}],"game":{"entryMap":"BrokenLayer","scenesDir":"assets/scenes"}}"#,
            )
            .unwrap();
            fs::write(
                bad_root.join("assets/scenes/main.scene"),
                "game_scene Main { @storyline(\"main\") { @say(\"\") { \"hi\" } } }\n",
            )
            .unwrap();
            fs::write(bad_root.join("data/maps/BrokenLayer/map.tmx.json"), bad_tmx).unwrap();
            let mut sq_png = Vec::new();
            {
                let mut enc = png::Encoder::new(&mut sq_png, 16, 16);
                enc.set_color(png::ColorType::Rgba);
                enc.set_depth(png::BitDepth::Eight);
                let mut writer = enc.write_header().unwrap();
                writer.write_image_data(&vec![255u8; 16 * 16 * 4]).unwrap();
            }
            fs::write(bad_root.join("data/maps/BrokenLayer/tileset.png"), sq_png).unwrap();
            let bad_diags = diagnose_with_options(bad_root, false).unwrap();
            assert!(
                bad_diags
                    .map_diags
                    .iter()
                    .any(|d| d.contains("BrokenLayer") && d.contains("invalid TMX schema")),
                "case `{case_name}` must fail TMX schema check, got: {:?}",
                bad_diags.map_diags
            );
        }

        // `check_scene_in_project` must allow repairing one broken `.scene` file even
        // when an unrelated `.scene` or `.gui` file in the project is broken, while
        // still rejecting syntax errors in the edited file or breaking an `@import` consumer!
        let mcp_dir = tempfile::tempdir().unwrap();
        let mcp_root = mcp_dir.path();
        fs::create_dir_all(mcp_root.join("assets/scenes")).unwrap();
        fs::create_dir_all(mcp_root.join("assets/ui")).unwrap();
        let mcp_manifest_json = r#"{"name":"McpRepair","dataRoot":"./data","activities":[{"id":"ui","type":"ui","enabled":true,"config":{"guiRoot":"assets/ui"}}],"game":{"scenesDir":"assets/scenes"}}"#;
        fs::write(mcp_root.join(".dotzuki-editor.json"), mcp_manifest_json).unwrap();
        let mcp_manifest: Manifest = serde_json::from_str(mcp_manifest_json).unwrap();

        let scene_a = mcp_root.join("assets/scenes/SceneA.scene");
        let scene_b = mcp_root.join("assets/scenes/SceneB.scene");
        let broken_gui = mcp_root.join("assets/ui/Broken.gui");
        fs::write(&scene_a, "game_scene SceneA { UNCLOSED").unwrap();
        fs::write(&scene_b, "game_scene SceneB { ALSO_BROKEN").unwrap();
        fs::write(&broken_gui, "screen BrokenGui { INVALID_WIDGET(").unwrap();

        // 1. Repairing SceneA with valid DSL succeeds despite SceneB and Broken.gui failing!
        let valid_a = "game_scene SceneA {\n  @storyline(\"main\") {\n    @say(\"\") { \"Repaired A!\" }\n  }\n}\n";
        let repair_diags = check_scene_in_project(mcp_root, &mcp_manifest, &scene_a, valid_a);
        assert!(
            repair_diags.is_empty(),
            "repairing SceneA must succeed despite unrelated broken files, got: {repair_diags:?}"
        );

        // 2. Writing invalid syntax to SceneA is still rejected even though SceneA was already broken!
        let still_bad = check_scene_in_project(
            mcp_root,
            &mcp_manifest,
            &scene_a,
            "game_scene SceneA { UNCLOSED",
        );
        assert!(
            !still_bad.is_empty(),
            "invalid target scene content must still be rejected"
        );

        // 3. `@import` parent traversal escaping above the project root MUST fail
        //    `diagnose_with_options` and `check_scene_in_project` just like `LoadedProject`!
        let escape_tmp = tempfile::tempdir().unwrap();
        let demo_root = escape_tmp.path().join("demo");
        fs::create_dir_all(demo_root.join("data/maps/Hometown")).unwrap();
        fs::create_dir_all(demo_root.join("assets/scenes")).unwrap();
        let demo_manifest_json = r#"{"name":"Demo","dataRoot":"./data","activities":[{"id":"maps","type":"map","enabled":true,"config":{"mapsDir":"maps"}},{"id":"scripts","type":"script","enabled":true,"config":{"scriptsDir":"maps"}}],"game":{"scenesDir":"assets/scenes"}}"#;
        fs::write(demo_root.join(".dotzuki-editor.json"), demo_manifest_json).unwrap();
        fs::write(
            demo_root.join("data/maps/Hometown/common.scene"),
            "game_scene Common {\n  @storyline(\"helper\") { heal() }\n}\n",
        )
        .unwrap();
        let escaping_scene = "@import \"../../../../demo/data/maps/Hometown/common.scene\"\ngame_scene Hometown {\n  @storylines { helper() }\n}\n";
        let hometown_scene_path = demo_root.join("data/maps/Hometown/script.scene");
        fs::write(&hometown_scene_path, escaping_scene).unwrap();
        let escape_diags = diagnose_with_options(&demo_root, false).unwrap();
        assert!(
            escape_diags
                .report
                .diagnostics
                .iter()
                .any(|d| d.contains("@import") && d.contains("not found")),
            "project-root-escaping @import must fail dotzuki check, got: {:?}",
            escape_diags.report.diagnostics
        );
        let demo_manifest: Manifest = serde_json::from_str(demo_manifest_json).unwrap();
        let mcp_escape_diags = check_scene_in_project(
            &demo_root,
            &demo_manifest,
            &hometown_scene_path,
            escaping_scene,
        );
        assert!(
            mcp_escape_diags
                .iter()
                .any(|d| d.contains("@import") && d.contains("not found")),
            "project-root-escaping @import must fail check_scene_in_project, got: {mcp_escape_diags:?}"
        );

        // 4. Mapless dialogue-only project with `warpTo("Missing", 1, 1)` MUST fail under `--strict`!
        let mapless_tmp = tempfile::tempdir().unwrap();
        let mapless_root = mapless_tmp.path();
        fs::create_dir_all(mapless_root.join("assets/scenes")).unwrap();
        fs::write(
            mapless_root.join(".dotzuki-editor.json"),
            r#"{"name":"MaplessStrict","dataRoot":"./data","activities":[],"game":{"scenesDir":"assets/scenes"}}"#,
        )
        .unwrap();
        fs::write(
            mapless_root.join("assets/scenes/main.scene"),
            "game_scene Main {\n  @storylines {\n    warpTo(\"Missing\", 1, 1)\n  }\n}\n",
        )
        .unwrap();
        let mapless_strict = diagnose_with_options(mapless_root, true).unwrap();
        assert!(
            mapless_strict
                .scene_diags
                .iter()
                .any(|d| d.contains("warpTo(\"Missing\"") && d.contains("nonexistent map")),
            "strict check on mapless project must reject warpTo('Missing', ...), got: {:?}",
            mapless_strict.scene_diags
        );

        // 5. Exact map identifier lookup semantics + bounded TMX collision allocation +
        //    fallback GUI root discovery (`title-screen.guiRoot` and default `assets/ui`).
        let exact_tmp = tempfile::tempdir().unwrap();
        let exact_root = exact_tmp.path();
        fs::create_dir_all(exact_root.join("assets/scenes")).unwrap();
        fs::create_dir_all(exact_root.join("assets/ui")).unwrap();
        fs::create_dir_all(exact_root.join("data/maps/Hometown")).unwrap();
        fs::create_dir_all(exact_root.join("data/maps/HugeMap")).unwrap();
        fs::write(
            exact_root.join("assets/scenes/main.scene"),
            "game_scene Main {\n  @storylines {\n    @say(\"\") { \"Hi\" }\n  }\n}\n",
        )
        .unwrap();
        // No `ui` or `title-screen` activity in manifest -> `assets/ui` fallback must still be checked!
        fs::write(
            exact_root.join("assets/ui/BrokenFallback.gui"),
            "screen BrokenFallback { INVALID_WIDGET(",
        )
        .unwrap();
        // Valid 2x2 Hometown TMX + 16x16 PNG tileset + warps with whitespace-padded `dest_map`.
        fs::write(
            exact_root.join("data/maps/Hometown/map.tmx.json"),
            r#"{"width":2,"height":2,"tilewidth":16,"tileheight":16,"layers":[{"name":"ground","type":"tilelayer","width":2,"height":2,"data":[1,1,1,1]},{"name":"collision","type":"tilelayer","width":2,"height":2,"data":[0,0,0,0]}],"tilesets":[{"firstgid":1,"name":"ts","tilewidth":16,"tileheight":16,"tilecount":1}]}"#,
        )
        .unwrap();
        let mut ts_png = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut ts_png, 16, 16);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            enc.write_header()
                .unwrap()
                .write_image_data(&vec![100u8; 16 * 16 * 4])
                .unwrap();
        }
        fs::write(exact_root.join("data/maps/Hometown/tileset.png"), &ts_png).unwrap();
        fs::write(
            exact_root.join("data/maps/Hometown/objects.json"),
            r#"{"warps":[{"x":0,"y":0,"dest_map":" Hometown ","dest_x":1,"dest_y":1},{"x":1,"y":0,"dest_map":"   ","dest_x":1,"dest_y":1},{"x":0,"y":1,"dest_map":"","dest_x":0,"dest_y":0}]}"#,
        )
        .unwrap();
        // Malformed 65535x65535 TMX with empty layers must fail cleanly without allocating ~4 GiB!
        fs::write(
            exact_root.join("data/maps/HugeMap/map.tmx.json"),
            r#"{"width":65535,"height":65535,"tilewidth":16,"tileheight":16,"layers":[],"tilesets":[]}"#,
        )
        .unwrap();
        fs::write(
            exact_root.join(".dotzuki-editor.json"),
            r#"{"name":"ExactMapAndFallbackGui","dataRoot":"./data","activities":[{"id":"maps","type":"map","enabled":true,"config":{"mapsDir":"maps"}}],"game":{"entryMap":" Hometown ","scenesDir":"assets/scenes"}}"#,
        )
        .unwrap();

        let exact_diags = diagnose_with_options(exact_root, true).unwrap();
        assert!(
            exact_diags
                .report
                .diagnostics
                .iter()
                .any(|d| d.contains("BrokenFallback.gui")),
            "default assets/ui fallback GUI root must be checked even without a ui activity, got: {:?}",
            exact_diags.report.diagnostics
        );
        assert!(
            exact_diags
                .map_diags
                .iter()
                .any(|d| d.contains("game.entryMap ' Hometown '")),
            "whitespace-padded game.entryMap must fail check matching LoadedProject::entry_map, got: {:?}",
            exact_diags.map_diags
        );
        assert!(
            exact_diags
                .map_diags
                .iter()
                .any(|d| d.contains("targets nonexistent map ' Hometown '")),
            "whitespace-padded warp.dest_map must fail check matching runtime warp lookup, got: {:?}",
            exact_diags.map_diags
        );
        assert!(
            exact_diags
                .map_diags
                .iter()
                .any(|d| d.contains("targets nonexistent map '   '")),
            "whitespace-only warp.dest_map must fail check matching runtime `!dest_map.is_empty()`, got: {:?}",
            exact_diags.map_diags
        );
        assert!(
            exact_diags
                .map_diags
                .iter()
                .any(|d| d.contains("HugeMap") && d.contains("invalid or oversized dimensions 65535x65535")),
            "65535x65535 TMX must be rejected by cell budget before allocating collision grid, got: {:?}",
            exact_diags.map_diags
        );
    }
}
