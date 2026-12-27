use std::collections::hash_map::DefaultHasher;
use std::fs::{self, File};
use std::hash::{Hash, Hasher};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use serde_json;

use crate::ast;
use crate::codegen::js_storyline;
use crate::codegen::js_variables;
use crate::codegen::json_atlas;
use crate::codegen::json_theme;
use crate::codegen::json_ui;
use crate::lexer;
use crate::parser;
use crate::sourcemap;

// ── Routing table entry ────────────────────────────────────────────────────

/// A single routing entry mapping (map, npc/onEnter) → storyline function.
/// This is the dispatch table the engine uses to decide which storyline
/// to activate when a player interacts with an NPC or enters a map.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct RouteEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scene: Option<String>,
    pub map: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub npc: Option<String>,
    #[serde(rename = "onEnter", skip_serializing_if = "is_false", default)]
    pub on_enter: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub coords: Vec<(u16, u16)>,
    pub storyline: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<i32>,
}

fn is_false(b: &bool) -> bool {
    !*b
}

// ── Compile output variants ────────────────────────────────────────────────

#[derive(Debug)]
pub enum CompileOutput {
    Scene {
        name: String,
        js: String,
        /// Routing entries extracted from storylines with @trigger declarations
        routes: Vec<RouteEntry>,
        /// `(importing_scene, storyline, declaring_scene)` provenance triples for
        /// `@import`-inherited storylines whose triggers were stripped on copy.
        imported_storylines: Vec<(String, String, String)>,
        source_path: String,
    },
    UILayout {
        name: String,
        json: String,
        source_path: String,
    },
    Theme {
        name: String,
        json: String,
        source_path: String,
    },
    Style {
        name: String,
        json: String,
        source_path: String,
    },
    /// A declarations-only `.gui` prelude (e.g. `components.gui`): no
    /// artifact is emitted — the declarations are collected by
    /// [`compile_dirs`] and pre-registered when compiling screen files.
    ComponentDecls,
}

// ── File discovery ──────────────────────────────────────────────────────────

pub const DSL_EXTENSIONS: &[&str] = &["scene", "gui", "theme", "style"];

pub fn find_search_dirs(manifest_path: &Path) -> Vec<PathBuf> {
    let mut dirs = Vec::new();

    let examples_dir = manifest_path.join("..").join("..").join("examples");
    if examples_dir.exists() {
        if let Ok(entries) = fs::read_dir(&examples_dir) {
            for entry in entries.flatten() {
                let assets = entry.path().join("assets");
                if assets.exists() {
                    dirs.push(assets);
                }
            }
        }
    }

    // The `examples/*/assets` and `dotzuki-template/assets` entries below are
    // generic search dirs shared by every game project. Games that need extra
    // dirs (e.g. their own data tree) inject them via `DOTZUKI_DSL_DIRS`.
    let template_dir = manifest_path
        .join("..")
        .join("dotzuki-template")
        .join("assets");
    if template_dir.exists() {
        dirs.push(template_dir);
    }

    let crate_assets = manifest_path.join("assets");
    if crate_assets.exists() {
        dirs.push(crate_assets);
    }

    dirs
}

/// Merge extra search dirs (a `:`-separated list such as the `DOTZUKI_DSL_DIRS`
/// environment variable) with the built-in `find_search_dirs` results.
/// Extra dirs come first; duplicates are removed preserving order.
pub fn merge_search_dirs(extra: Option<&str>, manifest_path: &Path) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(value) = extra {
        for part in value.split(':') {
            let part = part.trim();
            if !part.is_empty() {
                dirs.push(PathBuf::from(part));
            }
        }
    }
    dirs.extend(find_search_dirs(manifest_path));
    let mut seen = std::collections::HashSet::new();
    dirs.retain(|d| seen.insert(d.clone()));
    dirs
}

/// Public API: discover all DSL files recursively under `root`.
pub fn discover_dsl_files(root: &Path) -> Vec<(String, String)> {
    let mut files = Vec::new();
    if root.exists() {
        scan_dsl_files(root, &mut files);
    }
    files
}

fn scan_dsl_files(dir: &Path, files: &mut Vec<(String, String)>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };

    let mut paths: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
    paths.sort();

    for path in paths {
        let Some(file_name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };

        if file_name.starts_with('.') || file_name == "node_modules" || file_name == "target" {
            continue;
        }

        if path.is_dir() {
            scan_dsl_files(&path, files);
        } else if path.is_file() {
            if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
                if DSL_EXTENSIONS.contains(&ext) {
                    files.push((ext.to_string(), path.to_string_lossy().to_string()));
                }
            }
        }
    }
}

// ── DSL compilation ─────────────────────────────────────────────────────────

pub fn compile_dsl_file(
    ext: &str,
    content: &str,
    file_path: &str,
    out_dir: &Path,
) -> Result<CompileOutput, String> {
    compile_dsl_file_opt(ext, content, file_path, Some(out_dir))
}

/// Internal form of `compile_dsl_file` that accepts an optional output
/// directory: `None` skips all artifact writes (runtime/in-memory use).
fn compile_dsl_file_opt(
    ext: &str,
    content: &str,
    file_path: &str,
    out_dir: Option<&Path>,
) -> Result<CompileOutput, String> {
    compile_dsl_file_opt_with_components(ext, content, file_path, out_dir, &[], &mut |_| {})
}

/// `compile_dsl_file_opt` with a shared component prelude: `.gui` files are
/// parsed with `decls` pre-registered, so screens may use custom component
/// types declared in a `components.gui` file elsewhere in the project.
fn compile_dsl_file_opt_with_components(
    ext: &str,
    content: &str,
    file_path: &str,
    out_dir: Option<&Path>,
    component_decls: &[ast::ComponentDecl],
    on_scene: &mut impl FnMut(ast::GameScene),
) -> Result<CompileOutput, String> {
    if ext == "scene" && !strip_scene_imports(content).0.is_empty() {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let mut cache = DiskImportCache::default();
            let (effective_rel_path, disk_sources, _) =
                cache.collect_transitive_imports(content, file_path, None);
            let mut source_map: std::collections::BTreeMap<String, (&str, &str)> = disk_sources
                .iter()
                .map(|(p, c)| (canonicalize_source_path(p), (p.as_str(), c.as_str())))
                .collect();
            let root_key = canonicalize_source_path(&effective_rel_path);
            source_map.insert(root_key, (effective_rel_path.as_str(), content));
            let (scene, imported_storylines) = parse_scene_with_imports_and_components(
                content,
                &effective_rel_path,
                &source_map,
                component_decls,
            )?;
            return emit_compiled_scene_output(
                scene,
                imported_storylines,
                file_path,
                out_dir,
                on_scene,
            );
        }
        #[cfg(target_arch = "wasm32")]
        {
            let mut source_map = std::collections::BTreeMap::new();
            source_map.insert(canonicalize_source_path(file_path), (file_path, content));
            let (scene, imported_storylines) = parse_scene_with_imports_and_components(
                content,
                file_path,
                &source_map,
                component_decls,
            )?;
            return emit_compiled_scene_output(
                scene,
                imported_storylines,
                file_path,
                out_dir,
                on_scene,
            );
        }
    }

    let (src, effective_ext) = match ext {
        "theme" | "style" => {
            let wrapped = format!("game_scene _auto {{ {}\n}}", content);
            (wrapped, ext.to_string())
        }
        _ => (content.to_string(), ext.to_string()),
    };

    let tokens = lexer::Lexer::new(&src, file_path)
        .tokenize()
        .map_err(|errors| {
            let msgs: Vec<String> = errors
                .iter()
                .map(|e| format!("{}:{}: {}", e.line, e.col, e.message))
                .collect();
            msgs.join("; ")
        })?;

    let (doc, parse_errors, semantic_errors) = if component_decls.is_empty() {
        parser::parse_and_validate(tokens, &src)
    } else {
        parser::parse_and_validate_with_components(tokens, &src, component_decls)
    };
    if !parse_errors.is_empty() {
        let msgs: Vec<String> = parse_errors.iter().map(|e| e.to_string()).collect();
        return Err(msgs.join("; "));
    }
    if !semantic_errors.is_empty() {
        let msgs: Vec<String> = semantic_errors.iter().map(|e| e.to_string()).collect();
        return Err(msgs.join("; "));
    }

    let doc = doc.ok_or_else(|| "parser returned no document".to_string())?;

    match (doc, effective_ext.as_str()) {
        (ast::Document::Scene(scene), "scene") => {
            emit_compiled_scene_output(scene, Vec::new(), file_path, out_dir, on_scene)
        }

        (ast::Document::Screen(ref screen), "gui") => {
            let name = screen.name.clone();
            let ui_json =
                json_ui::compile_screen(screen).map_err(|e| format!("UI codegen error: {}", e))?;
            if let Some(out_dir) = out_dir {
                let ui_path = out_dir.join(format!("{}.json", name));
                let ui_with_header = format!(
                    "// @generated by dotzuki-engine-dsl — do not edit.\n// Source: {}\n\n{}",
                    file_path, ui_json
                );
                write_if_changed(&ui_path, &ui_with_header);
            }

            Ok(CompileOutput::UILayout {
                name,
                json: ui_json,
                source_path: file_path.to_string(),
            })
        }

        // Declarations-only `.gui` prelude (e.g. `components.gui`): not an
        // error and no artifact — `compile_dirs` collects these declarations
        // and pre-registers them when compiling the project's screen files.
        (ast::Document::Components(_), "gui") => Ok(CompileOutput::ComponentDecls),

        (ast::Document::Scene(ref scene), "theme") => {
            if scene.themes.is_empty() {
                return Err("no @theme blocks found in .theme file".to_string());
            }
            for theme in &scene.themes {
                let name = theme.name.clone();
                let theme_json = json_theme::compile_theme(theme);
                if let Some(out_dir) = out_dir {
                    let theme_path = out_dir.join(format!("{}.json", name));
                    let theme_with_header = format!(
                        "// @generated by dotzuki-engine-dsl — do not edit.\n// Source: {}\n\n{}",
                        file_path, theme_json
                    );
                    write_if_changed(&theme_path, &theme_with_header);
                }
            }
            Ok(CompileOutput::Theme {
                name: scene.name.clone(),
                json: serde_json::Value::Array(
                    scene
                        .themes
                        .iter()
                        .map(|theme| serde_json::json!({"name":theme.name,"tokens":theme.tokens}))
                        .collect(),
                )
                .to_string(),
                source_path: file_path.to_string(),
            })
        }

        (ast::Document::Scene(ref scene), "style") => {
            if scene.styles.is_empty() {
                return Err("no @style blocks found in .style file".to_string());
            }
            let name = scene.name.clone();
            let styles_json = json_theme::compile_styles_resolved(&scene.styles);
            if let Some(out_dir) = out_dir {
                let styles_path = out_dir.join(format!("{}_styles.json", name));
                let styles_with_header = format!(
                    "// @generated by dotzuki-engine-dsl — do not edit.\n// Source: {}\n\n{}",
                    file_path, styles_json
                );
                write_if_changed(&styles_path, &styles_with_header);
            }

            Ok(CompileOutput::Style {
                name,
                json: styles_json,
                source_path: file_path.to_string(),
            })
        }

        (ref doc, ext) => {
            let kind = match doc {
                ast::Document::Scene(_) => "game_scene",
                ast::Document::Screen(_) => "screen",
                ast::Document::Components(_) => "component declarations",
            };
            Err(format!(
                "unexpected document variant ({}) for .{} file",
                kind, ext
            ))
        }
    }
}

// ── Batch compilation (library form of the build-script pipeline) ──────────

/// Parse `content` (a `.gui` file) and return its declarations when it is a
/// declarations-only component prelude (e.g. `components.gui`). Returns
/// `None` for screens and for files that fail to parse — the main
/// compilation pass reports those errors as diagnostics.
fn parse_component_prelude(content: &str, file_path: &str) -> Option<Vec<ast::ComponentDecl>> {
    let tokens = lexer::Lexer::new(content, file_path).tokenize().ok()?;
    let (doc, parse_errors, _) = parser::parse_and_validate(tokens, content);
    if !parse_errors.is_empty() {
        return None;
    }
    match doc {
        Some(ast::Document::Components(decls)) => Some(decls),
        _ => None,
    }
}

/// In-memory result of compiling every DSL file found under a set of
/// search directories.
///
/// This is the runtime-usable counterpart of the build script: the same
/// discovery → compile → sort → conflict-detection pipeline, with warnings
/// collected into `diagnostics` instead of being printed.
#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct CompileReport {
    /// `(name, js, source_path)` for each compiled `.scene`, sorted by name.
    pub scenes: Vec<(String, String, String)>,
    /// `(name, json, source_path)` for each compiled `.gui`, sorted by name.
    pub ui_layouts: Vec<(String, String, String)>,
    /// `(name, json, source_path)` for each compiled `.theme`, sorted by name.
    /// JSON array of named token sets, including multi-theme files.
    pub themes: Vec<(String, String, String)>,
    /// `(name, json, source_path)` for each compiled `.style`, sorted by name.
    /// JSON array of named styles after inheritance.
    pub styles: Vec<(String, String, String)>,
    /// Routing entries collected from all scenes, in compile order.
    pub routes: Vec<RouteEntry>,
    /// `(importing_scene, storyline_name, declaring_scene)` provenance triples
    /// for storylines inherited via `@import`, sorted deterministically.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub imported_storylines: Vec<(String, String, String)>,
    /// All discovered `(extension, path)` pairs that were attempted,
    /// sorted by path.
    pub files: Vec<(String, String)>,
    /// Non-fatal problems: unreadable files, compile failures, route
    /// conflicts (same wording the build script emits as `cargo:warning`).
    pub diagnostics: Vec<String>,
}

/// Compile every DSL file discoverable under `dirs` into a `CompileReport`.
///
/// When `dsl_out_dir` is `Some`, compiled artifacts (`.js` / `.json` files)
/// are written there exactly as the build script does; `None` skips all
/// disk writes (runtime/in-memory use).
pub fn compile_dirs(dirs: &[&Path], dsl_out_dir: Option<&Path>) -> CompileReport {
    let mut discovered: Vec<(String, String)> = Vec::new();
    for dir in dirs {
        if dir.exists() {
            discovered.extend(discover_dsl_files(dir));
        }
    }

    let mut files: Vec<(String, String, String)> = Vec::new();
    let mut read_errors: Vec<String> = Vec::new();
    for (ext, path) in discovered {
        match fs::read_to_string(&path) {
            Ok(content) => files.push((ext, path, content)),
            Err(e) => read_errors.push(format!("Failed to read {}: {}", path, e)),
        }
    }

    let mut report = compile_files(&files, dsl_out_dir);
    read_errors.extend(std::mem::take(&mut report.diagnostics));
    report.diagnostics = read_errors;
    report
}

/// Reject calls to asynchronous `@storyline` subroutines inside synchronous
/// expression positions (conditions, `@each` sources, `@variables` initializers,
/// speaker/portrait expressions, nested arguments, or compound expressions).
/// Storyline subroutines may only be invoked as a statement (`helper()`) or as
/// the direct right-hand side of an assignment (`x = helper()`).
fn validate_scene_storyline_calls(
    scene: &ast::GameScene,
    storyline_names: &crate::hash::HashSet<String>,
) -> Result<(), String> {
    if storyline_names.is_empty() {
        return Ok(());
    }
    fn check_expr(
        expr: &ast::Expression,
        span: &ast::SourceSpan,
        storylines: &crate::hash::HashSet<String>,
    ) -> Result<(), String> {
        match expr {
            ast::Expression::Call { callee, args } => {
                if storylines.contains(callee) {
                    return Err(format!(
                        "{}:{}:{}: storyline '{}' is async and can only be called as a statement (`{}()`) or direct assignment (`x = {}()`), not inside a synchronous expression",
                        span.file, span.line_start, span.col_start, callee, callee, callee
                    ));
                }
                for a in args {
                    check_expr(a, span, storylines)?;
                }
            }
            ast::Expression::ArrayLit(items) => {
                for i in items {
                    check_expr(i, span, storylines)?;
                }
            }
            ast::Expression::UnaryOp { operand, .. } => check_expr(operand, span, storylines)?,
            ast::Expression::BinaryOp { left, right, .. } => {
                check_expr(left, span, storylines)?;
                check_expr(right, span, storylines)?;
            }
            ast::Expression::TernaryOp {
                condition,
                then_expr,
                else_expr,
            } => {
                check_expr(condition, span, storylines)?;
                check_expr(then_expr, span, storylines)?;
                check_expr(else_expr, span, storylines)?;
            }
            ast::Expression::ObjectLit(fields) => {
                for (_, v) in fields {
                    check_expr(v, span, storylines)?;
                }
            }
            ast::Expression::StringLit(_)
            | ast::Expression::NumberLit(_)
            | ast::Expression::BoolLit(_)
            | ast::Expression::Variable(_)
            | ast::Expression::Localized(_) => {}
        }
        Ok(())
    }

    fn check_stmts(
        stmts: &[ast::StoryStmt],
        storylines: &crate::hash::HashSet<String>,
    ) -> Result<(), String> {
        for stmt in stmts {
            match stmt {
                ast::StoryStmt::Speaker {
                    name,
                    portrait,
                    span,
                    ..
                }
                | ast::StoryStmt::Say {
                    name,
                    portrait,
                    span,
                    ..
                } => {
                    check_expr(name, span, storylines)?;
                    if let Some(p) = portrait {
                        check_expr(p, span, storylines)?;
                    }
                }
                ast::StoryStmt::Choice { options, .. } => {
                    for opt in options {
                        check_stmts(&opt.body, storylines)?;
                    }
                }
                ast::StoryStmt::If {
                    condition,
                    then_branch,
                    else_branch,
                    span,
                } => {
                    check_expr(condition, span, storylines)?;
                    check_stmts(then_branch, storylines)?;
                    check_stmts(else_branch, storylines)?;
                }
                ast::StoryStmt::Each {
                    source, body, span, ..
                } => {
                    check_expr(source, span, storylines)?;
                    check_stmts(body, storylines)?;
                }
                ast::StoryStmt::Assign { value, span, .. } => match value {
                    ast::Expression::Call { args, .. } => {
                        for a in args {
                            check_expr(a, span, storylines)?;
                        }
                    }
                    other => check_expr(other, span, storylines)?,
                },
                ast::StoryStmt::Command { args, span, .. } => {
                    for a in args {
                        check_expr(a, span, storylines)?;
                    }
                }
                ast::StoryStmt::Return { .. } | ast::StoryStmt::Run { .. } => {}
            }
        }
        Ok(())
    }

    if let Some(vars) = &scene.variables {
        for decl in &vars.decls {
            check_expr(&decl.value, &decl.span, storyline_names)?;
        }
    }
    if let Some(onload) = &scene.on_load {
        check_stmts(&onload.statements, storyline_names)?;
    }
    for sl in &scene.storylines {
        check_stmts(&sl.statements, storyline_names)?;
    }
    Ok(())
}

/// Extract top-level `@import "path.scene"` directives located outside line
/// comments (`//`), block comments (`/* ... */`), string literals, and `{ ... }`
/// blocks, returning `(import_paths, stripped_source)` with every newline
/// preserved 1:1 so downstream lexer/parser line numbers remain exact.
fn strip_scene_imports(source: &str) -> (Vec<String>, String) {
    let mut imports = Vec::new();
    let mut out = String::with_capacity(source.len());
    let bytes = source.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut brace_depth = 0usize;

    while i < len {
        let b = bytes[i];
        if b == b'/' && bytes.get(i + 1) == Some(&b'/') {
            let start = i;
            i += 2;
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            out.push_str(&source[start..i]);
            continue;
        }
        if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
            let start = i;
            i += 2;
            while i < len {
                if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
                    i += 2;
                    break;
                }
                i += 1;
            }
            out.push_str(&source[start..i]);
            continue;
        }
        if b == b'"' || b == b'\'' {
            let quote = b;
            let start = i;
            i += 1;
            while i < len {
                if bytes[i] == b'\\' {
                    i += 1;
                    if i < len {
                        i += source[i..].chars().next().map_or(1, char::len_utf8);
                    }
                    continue;
                }
                if bytes[i] == quote {
                    i += 1;
                    break;
                }
                i += 1;
            }
            out.push_str(&source[start..i]);
            continue;
        }
        if b == b'{' {
            brace_depth += 1;
            out.push('{');
            i += 1;
            continue;
        }
        if b == b'}' {
            brace_depth = brace_depth.saturating_sub(1);
            out.push('}');
            i += 1;
            continue;
        }
        if brace_depth == 0
            && b == b'@'
            && source[i..].starts_with("@import")
            && !bytes
                .get(i + 7)
                .is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_')
        {
            let mut j = i + 7;
            while j < len && matches!(bytes[j], b' ' | b'\t') {
                j += 1;
            }
            if bytes.get(j) == Some(&b'"') {
                j += 1;
                let mut path = String::new();
                let mut closed = false;
                while j < len {
                    match bytes[j] {
                        b'\n' | b'\r' => break,
                        b'\\' => {
                            j += 1;
                            if let Some(ch) = source.get(j..).and_then(|s| s.chars().next()) {
                                match ch {
                                    '"' | '\\' | '\'' => path.push(ch),
                                    'n' => path.push('\n'),
                                    't' => path.push('\t'),
                                    'r' => path.push('\r'),
                                    other => {
                                        path.push('\\');
                                        path.push(other);
                                    }
                                }
                                j += ch.len_utf8();
                            }
                        }
                        b'"' => {
                            j += 1;
                            closed = true;
                            break;
                        }
                        _ => {
                            let ch = source[j..].chars().next().unwrap();
                            path.push(ch);
                            j += ch.len_utf8();
                        }
                    }
                }
                if closed {
                    while j < len && matches!(bytes[j], b' ' | b'\t') {
                        j += 1;
                    }
                    if bytes.get(j) == Some(&b';') {
                        j += 1;
                    }
                    imports.push(path);
                    let line_start = out.rfind('\n').map_or(0, |idx| idx + 1);
                    if out[line_start..].bytes().all(|c| matches!(c, b' ' | b'\t')) {
                        out.truncate(line_start);
                        while j < len && matches!(bytes[j], b' ' | b'\t') {
                            j += 1;
                        }
                    }
                    i = j;
                    continue;
                }
            }
        }
        let ch = source[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    (imports, out)
}

/// Normalize a virtual or filesystem scene path into a canonical forward-slash
/// key (preserving leading `/` or Windows drive prefix) so `@import` resolution
/// matches deterministically without scanning unrelated directories.
fn canonicalize_source_path(path: &str) -> String {
    let norm = path.replace('\\', "/");
    let (prefix, rest) = if let Some(stripped) = norm.strip_prefix('/') {
        ("/", stripped)
    } else if norm.as_bytes().get(1) == Some(&b':') {
        let (drive, after_colon) = norm.split_at(2);
        (drive, after_colon.trim_start_matches('/'))
    } else {
        ("", norm.as_str())
    };
    let mut parts: Vec<&str> = Vec::new();
    for seg in rest.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    match prefix {
        "" => parts.join("/"),
        "/" => format!("/{}", parts.join("/")),
        drive => {
            if parts.is_empty() {
                format!("{drive}/")
            } else {
                format!("{drive}/{}", parts.join("/"))
            }
        }
    }
}

/// Resolve an `@import "rel"` path strictly relative to `importer_path` against
/// deterministically ordered `sources`, rejecting missing targets, absolute
/// paths, or `..` segments that escape above the root directory.
fn resolve_import_path<'a>(
    importer_path: &str,
    import_rel: &str,
    sources: &std::collections::BTreeMap<String, (&'a str, &'a str)>,
) -> Option<(String, &'a str, &'a str)> {
    let rel_norm = import_rel.trim().replace('\\', "/");
    if rel_norm.is_empty() || rel_norm.starts_with('/') || rel_norm.as_bytes().get(1) == Some(&b':')
    {
        return None;
    }
    let importer_canon = canonicalize_source_path(importer_path);
    let (prefix, rest) = if let Some(stripped) = importer_canon.strip_prefix('/') {
        ("/", stripped)
    } else if importer_canon.as_bytes().get(1) == Some(&b':') {
        let (drive, after_colon) = importer_canon.split_at(2);
        (drive, after_colon.trim_start_matches('/'))
    } else {
        ("", importer_canon.as_str())
    };
    let base_dir = rest.rsplit_once('/').map(|(dir, _)| dir).unwrap_or("");
    let mut parts: Vec<&str> = if base_dir.is_empty() {
        Vec::new()
    } else {
        base_dir.split('/').collect()
    };
    for seg in rel_norm.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other),
        }
    }
    if parts.is_empty() {
        return None;
    }
    let joined = match prefix {
        "" => parts.join("/"),
        "/" => format!("/{}", parts.join("/")),
        drive => format!("{drive}/{}", parts.join("/")),
    };
    let &(orig_path, src) = sources.get(&joined)?;
    Some((joined, orig_path, src))
}

fn collect_expr_var_refs(expr: &ast::Expression, out: &mut Vec<String>) {
    match expr {
        ast::Expression::Variable(name) => {
            if !out.contains(name) {
                out.push(name.clone());
            }
        }
        ast::Expression::ArrayLit(items) => {
            for item in items {
                collect_expr_var_refs(item, out);
            }
        }
        ast::Expression::ObjectLit(fields) => {
            for (_, val) in fields {
                collect_expr_var_refs(val, out);
            }
        }
        ast::Expression::Call { args, .. } => {
            for arg in args {
                collect_expr_var_refs(arg, out);
            }
        }
        ast::Expression::UnaryOp { operand, .. } => collect_expr_var_refs(operand, out),
        ast::Expression::BinaryOp { left, right, .. } => {
            collect_expr_var_refs(left, out);
            collect_expr_var_refs(right, out);
        }
        ast::Expression::TernaryOp {
            condition,
            then_expr,
            else_expr,
        } => {
            collect_expr_var_refs(condition, out);
            collect_expr_var_refs(then_expr, out);
            collect_expr_var_refs(else_expr, out);
        }
        ast::Expression::StringLit(_)
        | ast::Expression::NumberLit(_)
        | ast::Expression::BoolLit(_)
        | ast::Expression::Localized(_) => {}
    }
}

/// Topologically order merged `@variables` declarations so overriding an
/// imported variable preserves initializer dependencies in both directions
/// (imported initializers depending on a locally overridden variable, or a
/// local override depending on other local/imported variables), picking the
/// earliest declaration index whenever multiple variables are ready.
fn order_merged_variable_decls(
    decls: Vec<ast::VariableDecl>,
) -> Result<Vec<ast::VariableDecl>, String> {
    let n = decls.len();
    if n == 0 {
        return Ok(decls);
    }
    let name_to_idx: std::collections::HashMap<String, usize> = decls
        .iter()
        .enumerate()
        .map(|(i, d)| (d.name.clone(), i))
        .collect();

    let mut in_degree = vec![0usize; n];
    let mut dependents: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (i, decl) in decls.iter().enumerate() {
        let mut refs = Vec::new();
        collect_expr_var_refs(&decl.value, &mut refs);
        for r in refs {
            if r == decl.name {
                return Err(format!(
                    "{}:{}: circular @variables initializer dependency involving '{}'",
                    decl.span.line_start, decl.span.col_start, decl.name
                ));
            }
            if let Some(&dep_idx) = name_to_idx.get(&r) {
                dependents[dep_idx].push(i);
                in_degree[i] += 1;
            }
        }
    }

    let mut emitted = vec![false; n];
    let mut ordered_indices = Vec::with_capacity(n);
    for _ in 0..n {
        let Some(next) = (0..n).find(|&i| !emitted[i] && in_degree[i] == 0) else {
            let cyc = (0..n).find(|&i| !emitted[i]).unwrap();
            let d = &decls[cyc];
            return Err(format!(
                "{}:{}: circular @variables initializer dependency involving '{}'",
                d.span.line_start, d.span.col_start, d.name
            ));
        };
        emitted[next] = true;
        ordered_indices.push(next);
        for &dep in &dependents[next] {
            in_degree[dep] -= 1;
        }
    }

    let mut slots: Vec<Option<ast::VariableDecl>> = decls.into_iter().map(Some).collect();
    Ok(ordered_indices
        .into_iter()
        .map(|i| slots[i].take().unwrap())
        .collect())
}

fn validate_merged_scene_semantics(scene: &ast::GameScene) -> Result<(), String> {
    let semantic_errors = parser::validate_scene_semantics(scene);
    if !semantic_errors.is_empty() {
        let msgs: Vec<String> = semantic_errors
            .iter()
            .map(|e| format!("{}:{}: {e}", e.span().line_start, e.span().col_start))
            .collect();
        return Err(msgs.join("; "));
    }
    Ok(())
}

fn parse_single_scene(
    source: &str,
    file_path: &str,
    component_prelude: &[ast::ComponentDecl],
) -> Result<(Vec<String>, ast::GameScene), String> {
    let (imports, stripped) = strip_scene_imports(source);
    let tokens = lexer::Lexer::new(&stripped, file_path)
        .tokenize()
        .map_err(|errors| {
            let msgs: Vec<String> = errors
                .iter()
                .map(|e| format!("{}:{}: {}", e.line, e.col, e.message))
                .collect();
            msgs.join("; ")
        })?;
    let (doc, parse_errors) = if component_prelude.is_empty() {
        parser::parse_unvalidated(tokens, &stripped)
    } else {
        parser::parse_unvalidated_with_components(tokens, &stripped, component_prelude)
    };
    if !parse_errors.is_empty() {
        let msgs: Vec<String> = parse_errors
            .iter()
            .map(|e| format!("{}:{}: {e}", e.span().line_start, e.span().col_start))
            .collect();
        return Err(msgs.join("; "));
    }
    let doc = doc.ok_or_else(|| "parser returned no document".to_string())?;
    let ast::Document::Scene(scene) = doc else {
        return Err(format!("expected game_scene in {file_path}"));
    };
    if imports.is_empty() {
        validate_merged_scene_semantics(&scene)?;
    }
    Ok((imports, scene))
}

#[derive(Clone, Debug)]
struct DeclOrigin {
    origin_key: String,
    origin_path: String,
    declaring_scene: String,
}

#[derive(Clone)]
struct ResolvedSceneWithOrigins {
    scene: ast::GameScene,
    var_origins: std::collections::HashMap<String, DeclOrigin>,
    story_origins: std::collections::HashMap<String, DeclOrigin>,
    imported_storylines: Vec<(String, String, String)>,
}

fn resolve_scene_recursive<'a>(
    source: &'a str,
    file_path: &'a str,
    canon_key: &str,
    sources: &std::collections::BTreeMap<String, (&'a str, &'a str)>,
    component_prelude: &[ast::ComponentDecl],
    visiting: &mut std::collections::HashSet<String>,
    memo: &mut std::collections::HashMap<String, ResolvedSceneWithOrigins>,
) -> Result<ResolvedSceneWithOrigins, String> {
    if let Some(cached) = memo.get(canon_key) {
        return Ok(cached.clone());
    }
    let (imports, mut scene) = parse_single_scene(source, file_path, component_prelude)?;
    let self_origin = DeclOrigin {
        origin_key: canon_key.to_string(),
        origin_path: file_path.to_string(),
        declaring_scene: scene.name.clone(),
    };

    if imports.is_empty() {
        let mut var_origins = std::collections::HashMap::new();
        if let Some(ref vb) = scene.variables {
            for decl in &vb.decls {
                var_origins.insert(decl.name.clone(), self_origin.clone());
            }
        }
        let mut story_origins = std::collections::HashMap::new();
        for story in &scene.storylines {
            story_origins.insert(story.name.clone(), self_origin.clone());
        }
        let resolved = ResolvedSceneWithOrigins {
            scene,
            var_origins,
            story_origins,
            imported_storylines: Vec::new(),
        };
        memo.insert(canon_key.to_string(), resolved.clone());
        return Ok(resolved);
    }

    visiting.insert(canon_key.to_string());
    let mut direct_children = Vec::with_capacity(imports.len());
    let mut seen_direct = std::collections::HashSet::new();
    for rel in &imports {
        let (target_key, target_path, target_src) = resolve_import_path(file_path, rel, sources)
            .ok_or_else(|| format!("@import \"{rel}\" not found (from {file_path})"))?;
        if visiting.contains(&target_key) {
            visiting.remove(canon_key);
            return Err(format!("circular @import \"{rel}\" (from {file_path})"));
        }
        if !seen_direct.insert(target_key.clone()) {
            continue;
        }
        let child = match resolve_scene_recursive(
            target_src,
            target_path,
            &target_key,
            sources,
            component_prelude,
            visiting,
            memo,
        ) {
            Ok(c) => c,
            Err(e) => {
                visiting.remove(canon_key);
                return Err(e);
            }
        };
        direct_children.push(child);
    }
    visiting.remove(canon_key);

    let local_var_block = scene.variables.take();
    let mut local_var_overrides: std::collections::HashMap<String, ast::VariableDecl> =
        std::collections::HashMap::new();
    let mut local_var_order: Vec<String> = Vec::new();
    if let Some(ref vb) = local_var_block {
        for decl in &vb.decls {
            if !local_var_overrides.contains_key(&decl.name) {
                local_var_order.push(decl.name.clone());
            }
            local_var_overrides.insert(decl.name.clone(), decl.clone());
        }
    }
    let local_stories: std::collections::HashSet<String> =
        scene.storylines.iter().map(|s| s.name.clone()).collect();

    let mut imported_var_origins: std::collections::HashMap<String, DeclOrigin> =
        std::collections::HashMap::new();
    let mut effective_var_origins: std::collections::HashMap<String, DeclOrigin> =
        std::collections::HashMap::new();
    let mut merged_vars: Vec<ast::VariableDecl> = Vec::new();
    let mut placed_local_vars: std::collections::HashSet<String> = std::collections::HashSet::new();

    let mut imported_story_origins: std::collections::HashMap<String, DeclOrigin> =
        std::collections::HashMap::new();
    let mut effective_story_origins: std::collections::HashMap<String, DeclOrigin> =
        std::collections::HashMap::new();
    for s in &scene.storylines {
        effective_story_origins.insert(s.name.clone(), self_origin.clone());
    }
    let mut merged_stories: Vec<ast::Storyline> = Vec::new();
    let mut imported_storylines: Vec<(String, String, String)> = Vec::new();

    for child in direct_children {
        if let Some(vars) = child.scene.variables {
            for decl in vars.decls {
                if local_var_overrides.contains_key(&decl.name) {
                    if placed_local_vars.insert(decl.name.clone()) {
                        if let Some(override_decl) = local_var_overrides.get(&decl.name) {
                            effective_var_origins.insert(decl.name.clone(), self_origin.clone());
                            merged_vars.push(override_decl.clone());
                        }
                    }
                    continue;
                }
                let child_origin = child
                    .var_origins
                    .get(&decl.name)
                    .cloned()
                    .unwrap_or_else(|| self_origin.clone());
                if let Some(prev) = imported_var_origins.get(&decl.name) {
                    if prev.origin_key == child_origin.origin_key {
                        // Diamond import of the exact same underlying declaration.
                        continue;
                    }
                    return Err(format!(
                        "conflicting @import variable '{}' defined in both {} and {} (imported by {})",
                        decl.name, prev.origin_path, child_origin.origin_path, file_path
                    ));
                }
                imported_var_origins.insert(decl.name.clone(), child_origin.clone());
                effective_var_origins.insert(decl.name.clone(), child_origin);
                merged_vars.push(decl);
            }
        }
        for mut story in child.scene.storylines {
            if local_stories.contains(&story.name) {
                continue;
            }
            let child_origin = child
                .story_origins
                .get(&story.name)
                .cloned()
                .unwrap_or_else(|| self_origin.clone());
            if let Some(prev) = imported_story_origins.get(&story.name) {
                if prev.origin_key == child_origin.origin_key {
                    // Diamond import of the exact same underlying storyline.
                    continue;
                }
                return Err(format!(
                    "conflicting @import storyline '{}' defined in both {} and {} (imported by {})",
                    story.name, prev.origin_path, child_origin.origin_path, file_path
                ));
            }
            imported_story_origins.insert(story.name.clone(), child_origin.clone());
            // Trigger routes belong exclusively to the scene that locally
            // declared (or locally overrode) the storyline; importing scenes
            // inherit the callable storyline body and provenance.
            imported_storylines.push((
                scene.name.clone(),
                story.name.clone(),
                child_origin.declaring_scene.clone(),
            ));
            effective_story_origins.insert(story.name.clone(), child_origin);
            story.triggers.clear();
            merged_stories.push(story);
        }
    }

    for name in local_var_order {
        if !placed_local_vars.contains(&name) {
            if let Some(decl) = local_var_overrides.remove(&name) {
                effective_var_origins.insert(name, self_origin.clone());
                merged_vars.push(decl);
            }
        }
    }

    if !merged_vars.is_empty() {
        let ordered_vars = order_merged_variable_decls(merged_vars)?;
        let span = local_var_block
            .map(|vb| vb.span)
            .unwrap_or_else(|| scene.span.clone());
        scene.variables = Some(ast::VariablesBlock {
            decls: ordered_vars,
            span,
        });
    }
    scene.storylines.extend(merged_stories);
    validate_merged_scene_semantics(&scene)?;

    let resolved = ResolvedSceneWithOrigins {
        scene,
        var_origins: effective_var_origins,
        story_origins: effective_story_origins,
        imported_storylines,
    };
    memo.insert(canon_key.to_string(), resolved.clone());
    Ok(resolved)
}

fn parse_scene_with_imports(
    source: &str,
    file_path: &str,
    sources: &std::collections::BTreeMap<String, (&str, &str)>,
) -> Result<(ast::GameScene, Vec<(String, String, String)>), String> {
    parse_scene_with_imports_and_components(source, file_path, sources, &[])
}

fn parse_scene_with_imports_and_components(
    source: &str,
    file_path: &str,
    sources: &std::collections::BTreeMap<String, (&str, &str)>,
    component_prelude: &[ast::ComponentDecl],
) -> Result<(ast::GameScene, Vec<(String, String, String)>), String> {
    let root_key = canonicalize_source_path(file_path);
    let mut visiting = std::collections::HashSet::new();
    let mut memo = std::collections::HashMap::new();
    let resolved = resolve_scene_recursive(
        source,
        file_path,
        &root_key,
        sources,
        component_prelude,
        &mut visiting,
        &mut memo,
    )?;
    Ok((resolved.scene, resolved.imported_storylines))
}

/// Shared scene codegen & artifact emission used by both standalone scenes and
/// `@import`-merged scenes so JS, `_ui.json`, `_theme_<i>.json`, `_styles.json`,
/// `_atlas_<i>.json`, route entries, and `on_scene` AST delivery stay 1:1.
fn emit_compiled_scene_output(
    scene: ast::GameScene,
    imported_storylines: Vec<(String, String, String)>,
    file_path: &str,
    out_dir: Option<&Path>,
    on_scene: &mut impl FnMut(ast::GameScene),
) -> Result<CompileOutput, String> {
    let name = scene.name.clone();
    let mut sm = sourcemap::SourceMapBuilder::new(file_path, &format!("{}.js", name));
    let mut js = String::new();
    js.push_str("// @generated by dotzuki-engine-dsl — do not edit.\n");
    js.push_str(&format!("// Source: {}\n\n", file_path));

    if let Some(ref vars) = scene.variables {
        let vars_js = js_variables::compile_variables(vars, &mut sm);
        if !vars_js.is_empty() {
            js.push_str(&vars_js);
            js.push('\n');
        }
    }

    let mut routes = Vec::new();
    let module_vars: Vec<String> = scene
        .variables
        .as_ref()
        .map(|v| v.decls.iter().map(|d| d.name.clone()).collect())
        .unwrap_or_default();
    let storyline_names: crate::hash::HashSet<String> =
        scene.storylines.iter().map(|s| s.name.clone()).collect();
    let scene_bindings = ast::collect_scene_binding_names(&scene);
    validate_scene_storyline_calls(&scene, &storyline_names)?;

    for storyline in &scene.storylines {
        let sb = ast::StorylineBlock {
            statements: storyline.statements.clone(),
            span: storyline.span.clone(),
        };
        let story_js = js_storyline::compile_storyline_with_scene_bindings(
            &storyline.name,
            &sb,
            &mut sm,
            &module_vars,
            &storyline_names,
            &scene_bindings,
        );
        js.push_str(&story_js);
        js.push('\n');

        for trigger in &storyline.triggers {
            routes.push(RouteEntry {
                scene: Some(name.clone()),
                map: trigger.map.clone(),
                npc: trigger
                    .npc
                    .clone()
                    .or_else(|| trigger.npc_id.map(|id| id.to_string())),
                on_enter: trigger.on_enter,
                coords: trigger.coords.clone(),
                storyline: storyline.name.clone(),
                after: trigger.after.clone(),
                priority: trigger.priority,
            });
        }
    }

    if let Some(ref onload) = scene.on_load {
        let onload_js = js_storyline::compile_onload_with_scene_bindings(
            &name,
            onload,
            &mut sm,
            &module_vars,
            &storyline_names,
            &scene_bindings,
        );
        js.push_str(&onload_js);
        js.push('\n');
    }

    js.push_str(&sm.finalize());
    js.push('\n');

    let compiled_ui = match scene.ui {
        Some(ref ui) => {
            Some(json_ui::compile_ui(ui).map_err(|e| format!("UI codegen error: {}", e))?)
        }
        None => None,
    };

    if let Some(out_dir) = out_dir {
        let js_path = out_dir.join(format!("{}.js", name));
        write_if_changed(&js_path, &js);

        if let Some(ref ui_json) = compiled_ui {
            let ui_path = out_dir.join(format!("{}_ui.json", name));
            let ui_with_header = format!(
                "// @generated by dotzuki-engine-dsl — do not edit.\n// Source: {}\n\n{}",
                file_path, ui_json
            );
            write_if_changed(&ui_path, &ui_with_header);
        }

        for (i, theme) in scene.themes.iter().enumerate() {
            let theme_json = json_theme::compile_theme(theme);
            let theme_path = out_dir.join(format!("{}_theme_{}.json", name, i));
            let theme_with_header = format!(
                "// @generated by dotzuki-engine-dsl — do not edit.\n// Source: {}\n\n{}",
                file_path, theme_json
            );
            write_if_changed(&theme_path, &theme_with_header);
        }

        if !scene.styles.is_empty() {
            let styles_json = json_theme::compile_styles_resolved(&scene.styles);
            let styles_path = out_dir.join(format!("{}_styles.json", name));
            let styles_with_header = format!(
                "// @generated by dotzuki-engine-dsl — do not edit.\n// Source: {}\n\n{}",
                file_path, styles_json
            );
            write_if_changed(&styles_path, &styles_with_header);
        }

        for (i, atlas) in scene.atlases.iter().enumerate() {
            let atlas_json = json_atlas::compile_atlas(atlas);
            let atlas_path = out_dir.join(format!("{}_atlas_{}.json", name, i));
            let atlas_with_header = format!(
                "// @generated by dotzuki-engine-dsl — do not edit.\n// Source: {}\n\n{}",
                file_path, atlas_json
            );
            write_if_changed(&atlas_path, &atlas_with_header);
        }
    }

    on_scene(scene);
    Ok(CompileOutput::Scene {
        name,
        js,
        routes,
        imported_storylines,
        source_path: file_path.to_string(),
    })
}

fn compile_scene_with_imports(
    source: &str,
    file_path: &str,
    sources: &std::collections::BTreeMap<String, (&str, &str)>,
    out_dir: Option<&Path>,
    component_prelude: &[ast::ComponentDecl],
    on_scene: &mut impl FnMut(ast::GameScene),
) -> Result<CompileOutput, String> {
    if strip_scene_imports(source).0.is_empty() {
        return compile_dsl_file_opt_with_components(
            "scene",
            source,
            file_path,
            out_dir,
            component_prelude,
            on_scene,
        );
    }
    let (scene, imported_storylines) =
        parse_scene_with_imports_and_components(source, file_path, sources, component_prelude)?;
    emit_compiled_scene_output(scene, imported_storylines, file_path, out_dir, on_scene)
}

/// Compile an in-memory set of DSL files into a `CompileReport`.
///
/// `files` is a list of `(extension, path, content)` triples; `path` is used
/// only for diagnostics, `source_path` bookkeeping and route/map matching —
/// nothing is read from disk. This is the WASM-friendly counterpart of
/// [`compile_dirs`], which is a thin discover+read wrapper around it.
pub fn compile_files(
    files: &[(String, String, String)],
    dsl_out_dir: Option<&Path>,
) -> CompileReport {
    compile_files_with_scene_asts(files, dsl_out_dir, |_| {})
}

/// Compile each file once and deliver the validated scene ASTs to a native
/// runtime. The report, route order and generated assets match [`compile_files`].
pub fn compile_files_with_scene_asts(
    files: &[(String, String, String)],
    dsl_out_dir: Option<&Path>,
    mut on_scene: impl FnMut(ast::GameScene),
) -> CompileReport {
    let mut report = CompileReport::default();

    let mut files: Vec<(String, String, String)> = files.to_vec();
    files.sort_by(|a, b| a.1.cmp(&b.1));
    report.files = files
        .iter()
        .map(|(ext, path, _)| (ext.clone(), path.clone()))
        .collect();

    if let Some(out_dir) = dsl_out_dir {
        fs::create_dir_all(out_dir).ok();
    }

    // Pre-pass: collect shared component declarations from declarations-only
    // `.gui` files (e.g. `components.gui`). Screen files are then compiled
    // with these pre-registered so custom component types resolve across
    // files — mirroring how game build scripts seed their component prelude.
    // Prelude files themselves compile WITHOUT the seed: their local
    // declarations would otherwise collide with the seeded copy of the same
    // name (DuplicateComponentDecl).
    let mut component_prelude: Vec<ast::ComponentDecl> = Vec::new();
    let mut prelude_files: std::collections::HashSet<&str> = std::collections::HashSet::new();
    for (ext, path_str, content) in &files {
        if ext != "gui" {
            continue;
        }
        if let Some(decls) = parse_component_prelude(content, path_str) {
            component_prelude.extend(decls);
            prelude_files.insert(path_str.as_str());
        }
    }

    // Pre-pass: index raw `.scene` sources by canonicalized path in a
    // deterministic map so `@import "rel.scene"` directives resolve strictly
    // relative to the importing file.
    let scene_sources: std::collections::BTreeMap<String, (&str, &str)> = files
        .iter()
        .filter(|(ext, _, _)| ext == "scene")
        .map(|(_, p, c)| (canonicalize_source_path(p), (p.as_str(), c.as_str())))
        .collect();

    for (ext, path_str, content) in &files {
        let seed: &[ast::ComponentDecl] = if prelude_files.contains(path_str.as_str()) {
            &[]
        } else {
            &component_prelude
        };
        let mut record_scene = |scene: ast::GameScene| {
            if !scene.themes.is_empty() {
                let themes_json = serde_json::Value::Array(
                    scene
                        .themes
                        .iter()
                        .map(|theme| {
                            serde_json::json!({
                                "name": theme.name,
                                "tokens": theme.tokens,
                            })
                        })
                        .collect(),
                )
                .to_string();
                report
                    .themes
                    .push((scene.name.clone(), themes_json, path_str.clone()));
            }
            on_scene(scene);
        };
        let compiled = if ext == "scene" {
            compile_scene_with_imports(
                content,
                path_str,
                &scene_sources,
                dsl_out_dir,
                seed,
                &mut record_scene,
            )
        } else {
            compile_dsl_file_opt_with_components(
                ext,
                content,
                path_str,
                // GUI files are written once, after style and theme resolution.
                if ext == "gui" { None } else { dsl_out_dir },
                seed,
                &mut record_scene,
            )
        };
        match compiled {
            Ok(CompileOutput::Scene {
                name,
                js,
                routes,
                imported_storylines,
                source_path,
            }) => {
                report.scenes.push((name, js, source_path));
                report.routes.extend(routes);
                report.imported_storylines.extend(imported_storylines);
            }
            Ok(CompileOutput::UILayout {
                name,
                json,
                source_path,
            }) => {
                report.ui_layouts.push((name, json, source_path));
            }
            Ok(CompileOutput::Theme {
                name,
                json,
                source_path,
            }) => {
                report.themes.push((name, json, source_path));
            }
            Ok(CompileOutput::Style {
                name,
                json,
                source_path,
            }) => {
                report.styles.push((name, json, source_path));
            }
            // Declarations-only prelude: consumed by the pre-pass above.
            Ok(CompileOutput::ComponentDecls) => {}
            Err(msg) => {
                report
                    .diagnostics
                    .push(format!("Failed to compile {}: {}", path_str, msg));
            }
        }
    }

    report.scenes.sort_by(|a, b| a.0.cmp(&b.0));
    report.imported_storylines.sort();
    report.ui_layouts.sort_by(|a, b| a.0.cmp(&b.0));
    report.themes.sort_by(|a, b| a.0.cmp(&b.0));
    report.styles.sort_by(|a, b| a.0.cmp(&b.0));

    crate::codegen::responsive::resolve(&mut report);
    if let Some(dir) = dsl_out_dir {
        for (name, json, source) in &report.ui_layouts {
            write_if_changed(&dir.join(format!("{name}.json")), &format!(
                "// @generated by dotzuki-engine-dsl — do not edit.\n// Source: {source}\n\n{json}"));
        }
    }
    let conflict_result = crate::conflict::detect_conflicts(&report.routes);
    report.diagnostics.extend(conflict_result.warnings);

    report
}

// ── Idempotent output ───────────────────────────────────────────────────────

/// Compute a stable u64 hash for a string slice.
pub fn content_hash(s: &str) -> u64 {
    let mut h = DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

pub fn write_if_changed(path: &Path, content: &str) {
    let new_hash = content_hash(content);

    if path.exists() {
        if let Ok(existing) = fs::read_to_string(path) {
            if content_hash(&existing) == new_hash {
                return;
            }
        }
    }

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).ok();
    }

    let mut file = BufWriter::new(File::create(path).unwrap());
    file.write_all(content.as_bytes()).unwrap();
    file.flush().unwrap();
}

// ── Routing table JSON generation ──────────────────────────────────────────

/// Serialize all collected route entries to `storyline_routes.json` in `out_dir`.
pub fn generate_routing_table(out_dir: &Path, routes: &[RouteEntry]) {
    let dest_path = out_dir.join("storyline_routes.json");
    let payload = serde_json::json!({ "routes": routes });
    let json = serde_json::to_string_pretty(&payload).unwrap();
    write_if_changed(&dest_path, &json);
}

// ── embedded module generator ───────────────────────────────────────────────

pub fn generate_embedded_module(
    out_dir: &Path,
    scenes: &[(String, String, String)],
    ui_layouts: &[(String, String, String)],
    _themes: &[(String, String, String)],
    _styles: &[(String, String, String)],
) {
    let dest_path = out_dir.join("embedded_scenes.rs");
    let mut file = BufWriter::new(File::create(&dest_path).unwrap());

    writeln!(file, "// @generated by dotzuki-engine-dsl — do not edit.").unwrap();
    writeln!(file).unwrap();

    for (i, (name, _js, _src)) in scenes.iter().enumerate() {
        let js_abs = out_dir.join("dsl").join(format!("{}.js", name));
        writeln!(
            file,
            "static SCENE_JS_{}: &str = include_str!(r\"{}\");",
            i,
            js_abs.display()
        )
        .unwrap();
    }
    writeln!(file).unwrap();

    for (i, (name, _json, _src)) in ui_layouts.iter().enumerate() {
        let json_abs = out_dir.join("dsl").join(format!("{}.json", name));
        writeln!(
            file,
            "static UI_LAYOUT_{}: &str = include_str!(r\"{}\");",
            i,
            json_abs.display()
        )
        .unwrap();
    }
    writeln!(file).unwrap();

    writeln!(
        file,
        "/// Register all DSL-compiled scenes with a scene registrar."
    )
    .unwrap();
    writeln!(
        file,
        "/// The registrar must provide `register_scene_js(name: &str, js: &str)`."
    )
    .unwrap();
    let param_name = if scenes.is_empty() && ui_layouts.is_empty() {
        "_registrar"
    } else {
        "registrar"
    };
    writeln!(
        file,
        "pub fn load_embedded_scenes({}: &mut impl DslSceneRegistrar) {{",
        param_name
    )
    .unwrap();

    for (i, (name, _js, _src)) in scenes.iter().enumerate() {
        writeln!(
            file,
            "    registrar.register_scene_js(\"{}\", SCENE_JS_{});",
            name, i
        )
        .unwrap();
    }

    for (i, (name, _json, _src)) in ui_layouts.iter().enumerate() {
        writeln!(
            file,
            "    registrar.register_ui_layout(\"{}\", UI_LAYOUT_{});",
            name, i
        )
        .unwrap();
    }

    writeln!(file, "}}").unwrap();

    file.flush().unwrap();
}

/// Compile a `.scene` source string directly to JS (no disk I/O).
///
/// Used at runtime for hot-reload: when a `.scene` file changes,
/// the engine can re-compile it on the fly and feed the resulting
/// JS to the Boa script engine without needing a build step.
/// Extract configured DSL directories from a parsed `.dotzuki-editor.json`
/// manifest object, mirroring `dotzuki_runner::manifest::Manifest::dsl_dirs`
/// (`game.scenesDir ?? "assets/scenes"`, `script` `scriptsDir`, `story`
/// `scenesDir ?? "maps"`, and `ui` / `title-screen` `guiRoot ?? "assets/ui"`).
#[cfg(not(target_arch = "wasm32"))]
fn manifest_dsl_dirs(project_root: &Path, manifest: &serde_json::Value) -> Vec<PathBuf> {
    let data_root = manifest
        .get("dataRoot")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("data");
    let scenes_dir = manifest
        .get("game")
        .and_then(|g| g.get("scenesDir"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or("assets/scenes");
    let mut dirs = vec![project_root.join(scenes_dir)];
    let mut saw_gui_activity = false;
    if let Some(activities) = manifest
        .get("activities")
        .and_then(serde_json::Value::as_array)
    {
        for activity in activities {
            let kind = activity
                .get("type")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            let cfg = activity.get("config");
            let cfg_str = |key: &str| {
                cfg.and_then(|c| c.get(key))
                    .and_then(serde_json::Value::as_str)
                    .filter(|s| !s.is_empty())
            };
            match kind {
                "script" => {
                    if let Some(dir) = cfg_str("scriptsDir") {
                        dirs.push(project_root.join(data_root).join(dir));
                    }
                }
                "story" => {
                    let dir = cfg_str("scenesDir").unwrap_or("maps");
                    dirs.push(project_root.join(data_root).join(dir));
                }
                "ui" | "title-screen" => {
                    let dir = cfg_str("guiRoot").unwrap_or("assets/ui");
                    dirs.push(project_root.join(dir));
                    saw_gui_activity = true;
                }
                _ => {}
            }
        }
    }
    if !saw_gui_activity {
        dirs.push(project_root.join("assets/ui"));
    }
    dirs
}

#[cfg(not(target_arch = "wasm32"))]
fn path_to_rel_posix(base: &Path, full: &Path) -> String {
    let rel = full.strip_prefix(base).unwrap_or(full);
    rel.components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

#[cfg(not(target_arch = "wasm32"))]
fn resolve_relative_posix_import(importer_rel: &str, import_rel: &str) -> Option<String> {
    let rel_norm = import_rel.trim().replace('\\', "/");
    if rel_norm.is_empty() || rel_norm.starts_with('/') || rel_norm.as_bytes().get(1) == Some(&b':')
    {
        return None;
    }
    let importer_canon = canonicalize_source_path(importer_rel);
    if importer_canon.starts_with('/') || importer_canon.as_bytes().get(1) == Some(&b':') {
        return None;
    }
    let base_dir = importer_canon
        .rsplit_once('/')
        .map(|(dir, _)| dir)
        .unwrap_or("");
    let mut parts: Vec<&str> = if base_dir.is_empty() {
        Vec::new()
    } else {
        base_dir.split('/').collect()
    };
    for seg in rel_norm.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other),
        }
    }
    if parts.is_empty() {
        return None;
    }
    Some(parts.join("/"))
}

#[cfg(not(target_arch = "wasm32"))]
fn has_ignored_dsl_component(path: &Path) -> bool {
    path.components().any(|c| {
        let s = c.as_os_str().to_string_lossy();
        s.starts_with('.') || s == "node_modules" || s == "target"
    })
}

#[derive(Clone, Debug)]
pub(crate) struct DiskDependencyMeta {
    pub path: PathBuf,
    pub modified: std::time::SystemTime,
    pub content_hash: u64,
}

/// Shared cache for resolving and reading only the transitively referenced
/// `@import` `.scene` files across single-file or batch disk compilations
/// (`SceneAstProvider`, `SceneScriptProvider`, `scene_check`, `compile_dsl_file`),
/// avoiding `O(N²)` full-directory rescans.
#[derive(Default)]
pub(crate) struct DiskImportCache {
    #[cfg(not(target_arch = "wasm32"))]
    roots_by_parent: std::collections::HashMap<(PathBuf, Option<PathBuf>), (PathBuf, Vec<PathBuf>)>,
    #[cfg(not(target_arch = "wasm32"))]
    files_by_canon_path: std::collections::HashMap<PathBuf, (String, std::time::SystemTime, u64)>,
    #[cfg(test)]
    pub(crate) disk_reads: usize,
}

#[cfg(target_arch = "wasm32")]
impl DiskImportCache {
    pub(crate) fn seed_file(
        &mut self,
        _path: &Path,
        _text: &str,
        _modified: std::time::SystemTime,
        _hash: u64,
    ) {
    }

    pub(crate) fn collect_transitive_imports(
        &mut self,
        _source: &str,
        file_path: &str,
        _explicit_root: Option<&Path>,
    ) -> (String, Vec<(String, String)>, Vec<DiskDependencyMeta>) {
        (file_path.to_string(), Vec::new(), Vec::new())
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl DiskImportCache {
    pub(crate) fn seed_file(
        &mut self,
        path: &Path,
        text: &str,
        modified: std::time::SystemTime,
        hash: u64,
    ) {
        if let Ok(canon) = fs::canonicalize(path) {
            self.files_by_canon_path
                .entry(canon)
                .or_insert_with(|| (text.to_string(), modified, hash));
        }
    }

    fn read_cached_file(
        &mut self,
        canon_path: &Path,
    ) -> Result<(String, std::time::SystemTime, u64), std::io::Error> {
        if let Some(hit) = self.files_by_canon_path.get(canon_path) {
            return Ok(hit.clone());
        }
        #[cfg(test)]
        {
            self.disk_reads += 1;
        }
        let modified = fs::metadata(canon_path)
            .and_then(|m| m.modified())
            .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
        let text = fs::read_to_string(canon_path)?;
        let hash = content_hash(&text);
        self.files_by_canon_path
            .insert(canon_path.to_path_buf(), (text.clone(), modified, hash));
        Ok((text, modified, hash))
    }

    fn resolve_roots(
        &mut self,
        canon_parent: &Path,
        explicit_root: Option<&Path>,
    ) -> (PathBuf, Vec<PathBuf>) {
        let key = (
            canon_parent.to_path_buf(),
            explicit_root.map(Path::to_path_buf),
        );
        if let Some(cached) = self.roots_by_parent.get(&key) {
            return cached.clone();
        }
        let mut project_root: Option<PathBuf> = None;
        for anc in canon_parent.ancestors() {
            if anc.join(".dotzuki-editor.json").is_file() {
                project_root = Some(anc.to_path_buf());
                break;
            }
        }
        let resolved = if let Some(proj_root) = project_root {
            let manifest_path = proj_root.join(".dotzuki-editor.json");
            let raw_dirs = fs::read_to_string(&manifest_path)
                .ok()
                .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
                .map(|val| manifest_dsl_dirs(&proj_root, &val))
                .unwrap_or_else(|| vec![proj_root.clone()]);
            let mut canon_dirs = Vec::new();
            for dir in raw_dirs {
                let Ok(canon_dir) = fs::canonicalize(&dir) else {
                    continue;
                };
                if canon_dir.starts_with(&proj_root) && !canon_dirs.contains(&canon_dir) {
                    canon_dirs.push(canon_dir);
                }
            }
            (proj_root, canon_dirs)
        } else if let Some(canon_explicit) = explicit_root
            .and_then(|r| fs::canonicalize(r).ok())
            .filter(|r| canon_parent.starts_with(r))
        {
            (canon_explicit.clone(), vec![canon_explicit])
        } else {
            (canon_parent.to_path_buf(), vec![canon_parent.to_path_buf()])
        };
        self.roots_by_parent.insert(key, resolved.clone());
        resolved
    }

    /// Resolve `file_path` against its enclosing project/search roots and read
    /// ONLY the `.scene` files transitively referenced via `@import "..."`.
    pub(crate) fn collect_transitive_imports(
        &mut self,
        source: &str,
        file_path: &str,
        explicit_root: Option<&Path>,
    ) -> (String, Vec<(String, String)>, Vec<DiskDependencyMeta>) {
        if strip_scene_imports(source).0.is_empty() {
            return (file_path.to_string(), Vec::new(), Vec::new());
        }
        let raw_path = Path::new(file_path);
        let abs_file = if raw_path.is_absolute() {
            raw_path.to_path_buf()
        } else if let Ok(cwd) = std::env::current_dir() {
            cwd.join(raw_path)
        } else {
            raw_path.to_path_buf()
        };
        let Some(parent) = abs_file.parent() else {
            return (file_path.to_string(), Vec::new(), Vec::new());
        };
        let Ok(canon_parent) = fs::canonicalize(parent) else {
            return (file_path.to_string(), Vec::new(), Vec::new());
        };
        let canon_target = fs::canonicalize(&abs_file).unwrap_or_else(|_| {
            canon_parent.join(
                abs_file
                    .file_name()
                    .unwrap_or_else(|| std::ffi::OsStr::new("script.scene")),
            )
        });
        let (containment_root, search_dirs) = self.resolve_roots(&canon_parent, explicit_root);
        let effective_rel = path_to_rel_posix(&containment_root, &canon_target);

        let mut seen_rel = std::collections::HashSet::new();
        seen_rel.insert(canonicalize_source_path(&effective_rel));
        let mut seen_dep_paths = std::collections::HashSet::new();
        let mut disk_sources = Vec::new();
        let mut deps = Vec::new();

        fn walk_imports(
            cache: &mut DiskImportCache,
            containment_root: &Path,
            search_dirs: &[PathBuf],
            canon_target: &Path,
            importer_rel: &str,
            importer_src: &str,
            seen_rel: &mut std::collections::HashSet<String>,
            seen_dep_paths: &mut std::collections::HashSet<PathBuf>,
            disk_sources: &mut Vec<(String, String)>,
            deps: &mut Vec<DiskDependencyMeta>,
        ) {
            let (imports, _) = strip_scene_imports(importer_src);
            for rel in imports {
                let Some(target_rel) = resolve_relative_posix_import(importer_rel, &rel) else {
                    continue;
                };
                let target_rel_path = Path::new(&target_rel);
                if target_rel_path.extension().and_then(|e| e.to_str()) != Some("scene")
                    || has_ignored_dsl_component(target_rel_path)
                {
                    continue;
                }
                let target_key = canonicalize_source_path(&target_rel);
                if !seen_rel.insert(target_key) {
                    continue;
                }
                let candidate = containment_root.join(&target_rel);
                let Ok(canon_dep) = fs::canonicalize(&candidate) else {
                    continue;
                };
                if !canon_dep.is_file() || !canon_dep.starts_with(containment_root) {
                    continue;
                }
                let in_allowed_search_dir = search_dirs.iter().any(|sd| {
                    canon_dep
                        .strip_prefix(sd)
                        .is_ok_and(|rel_in_sd| !has_ignored_dsl_component(rel_in_sd))
                });
                if !in_allowed_search_dir {
                    continue;
                }
                let Ok((dep_text, dep_mtime, dep_hash)) = cache.read_cached_file(&canon_dep) else {
                    continue;
                };
                disk_sources.push((target_rel.clone(), dep_text.clone()));
                if canon_dep != canon_target && seen_dep_paths.insert(canon_dep.clone()) {
                    deps.push(DiskDependencyMeta {
                        path: canon_dep,
                        modified: dep_mtime,
                        content_hash: dep_hash,
                    });
                }
                walk_imports(
                    cache,
                    containment_root,
                    search_dirs,
                    canon_target,
                    &target_rel,
                    &dep_text,
                    seen_rel,
                    seen_dep_paths,
                    disk_sources,
                    deps,
                );
            }
        }

        walk_imports(
            self,
            &containment_root,
            &search_dirs,
            &canon_target,
            &effective_rel,
            source,
            &mut seen_rel,
            &mut seen_dep_paths,
            &mut disk_sources,
            &mut deps,
        );
        (effective_rel, disk_sources, deps)
    }
}

/// Parse and validate a `.scene` source file into its AST ([`ast::GameScene`]),
/// resolving relative `@import "..."` directives against `sources` (`(path, content)`
/// pairs). The draft `source` overrides any entry in `sources` sharing `file_path`.
pub fn compile_scene_to_ast_with_sources(
    source: &str,
    file_path: &str,
    sources: &[(String, String)],
) -> Result<ast::GameScene, String> {
    let mut source_map: std::collections::BTreeMap<String, (&str, &str)> = sources
        .iter()
        .map(|(p, c)| (canonicalize_source_path(p), (p.as_str(), c.as_str())))
        .collect();
    source_map.insert(canonicalize_source_path(file_path), (file_path, source));
    let (scene, _) = parse_scene_with_imports(source, file_path, &source_map)?;
    let storyline_names: crate::hash::HashSet<String> =
        scene.storylines.iter().map(|s| s.name.clone()).collect();
    validate_scene_storyline_calls(&scene, &storyline_names)?;
    Ok(scene)
}

/// Compile a `.scene` source string to JavaScript while resolving relative
/// `@import "..."` directives against `sources` (`(path, content)` pairs).
pub fn compile_scene_to_js_with_sources(
    source: &str,
    file_path: &str,
    sources: &[(String, String)],
) -> Result<String, String> {
    let scene = compile_scene_to_ast_with_sources(source, file_path, sources)?;
    emit_scene_js(&scene, file_path)
}

fn emit_scene_js(scene: &ast::GameScene, file_path: &str) -> Result<String, String> {
    let mut sm = sourcemap::SourceMapBuilder::new(file_path, &format!("{}.js", scene.name));
    let mut js = String::new();
    js.push_str("// @generated by dotzuki-engine-dsl\n");
    js.push_str(&format!("// Source: {}\n\n", file_path));

    if let Some(ref vars) = scene.variables {
        let vars_js = js_variables::compile_variables(vars, &mut sm);
        if !vars_js.is_empty() {
            js.push_str(&vars_js);
            js.push('\n');
        }
    }

    let module_vars: Vec<String> = scene
        .variables
        .as_ref()
        .map(|v| v.decls.iter().map(|d| d.name.clone()).collect())
        .unwrap_or_default();
    let storyline_names: crate::hash::HashSet<String> =
        scene.storylines.iter().map(|s| s.name.clone()).collect();
    let scene_bindings = ast::collect_scene_binding_names(scene);
    validate_scene_storyline_calls(scene, &storyline_names)?;

    for storyline in &scene.storylines {
        let sb = ast::StorylineBlock {
            statements: storyline.statements.clone(),
            span: storyline.span.clone(),
        };
        let story_js = js_storyline::compile_storyline_with_scene_bindings(
            &storyline.name,
            &sb,
            &mut sm,
            &module_vars,
            &storyline_names,
            &scene_bindings,
        );
        js.push_str(&story_js);
        js.push('\n');
    }

    if let Some(ref onload) = scene.on_load {
        let onload_js = js_storyline::compile_onload_with_scene_bindings(
            &scene.name,
            onload,
            &mut sm,
            &module_vars,
            &storyline_names,
            &scene_bindings,
        );
        js.push_str(&onload_js);
        js.push('\n');
    }

    js.push_str(&sm.finalize());
    js.push('\n');
    Ok(js)
}

/// Parse and validate a `.scene` source file into its AST ([`ast::GameScene`]),
/// running the same lexer/parser/semantic-validation pipeline as
/// [`compile_scene_to_js`]. Automatically resolves relative `@import` directives
/// against sibling/project `.scene` files when `file_path` points to disk.
pub fn compile_scene_to_ast(source: &str, file_path: &str) -> Result<ast::GameScene, String> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        compile_scene_to_ast_in_root(source, file_path, None)
    }
    #[cfg(target_arch = "wasm32")]
    {
        if !strip_scene_imports(source).0.is_empty() {
            return compile_scene_to_ast_with_sources(source, file_path, &[]);
        }
        compile_scene_to_ast_no_imports(source, file_path)
    }
}

pub(crate) fn compile_scene_to_ast_with_disk_cache(
    source: &str,
    file_path: &str,
    explicit_root: Option<&Path>,
    cache: &mut DiskImportCache,
) -> Result<(ast::GameScene, Vec<DiskDependencyMeta>), String> {
    if !strip_scene_imports(source).0.is_empty() {
        let (effective_path, disk_sources, deps) =
            cache.collect_transitive_imports(source, file_path, explicit_root);
        let scene = compile_scene_to_ast_with_sources(source, &effective_path, &disk_sources)?;
        return Ok((scene, deps));
    }
    Ok((
        compile_scene_to_ast_no_imports(source, file_path)?,
        Vec::new(),
    ))
}

pub(crate) fn compile_scene_to_js_with_disk_cache(
    source: &str,
    file_path: &str,
    explicit_root: Option<&Path>,
    cache: &mut DiskImportCache,
) -> Result<(String, Vec<DiskDependencyMeta>), String> {
    let (scene, deps) =
        compile_scene_to_ast_with_disk_cache(source, file_path, explicit_root, cache)?;
    let js = emit_scene_js(&scene, file_path)?;
    Ok((js, deps))
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn compile_scene_to_ast_in_root(
    source: &str,
    file_path: &str,
    explicit_root: Option<&Path>,
) -> Result<ast::GameScene, String> {
    let mut cache = DiskImportCache::default();
    compile_scene_to_ast_with_disk_cache(source, file_path, explicit_root, &mut cache)
        .map(|(scene, _)| scene)
}

#[cfg(not(target_arch = "wasm32"))]
#[allow(dead_code)]
pub(crate) fn compile_scene_to_js_in_root(
    source: &str,
    file_path: &str,
    explicit_root: Option<&Path>,
) -> Result<String, String> {
    let mut cache = DiskImportCache::default();
    compile_scene_to_js_with_disk_cache(source, file_path, explicit_root, &mut cache)
        .map(|(js, _)| js)
}

fn compile_scene_to_ast_no_imports(
    source: &str,
    file_path: &str,
) -> Result<ast::GameScene, String> {
    let doc = parse_scene_document(source, file_path)?;
    match doc {
        ast::Document::Scene(scene) => {
            let storyline_names: crate::hash::HashSet<String> =
                scene.storylines.iter().map(|s| s.name.clone()).collect();
            validate_scene_storyline_calls(&scene, &storyline_names)?;
            Ok(scene)
        }
        _ => Err("only .scene files are supported by this function".to_string()),
    }
}

fn parse_scene_document(source: &str, file_path: &str) -> Result<ast::Document, String> {
    let tokens = lexer::Lexer::new(source, file_path)
        .tokenize()
        .map_err(|errors| {
            errors
                .iter()
                .map(|e| format!("{}:{}: {}", e.line, e.col, e.message))
                .collect::<Vec<_>>()
                .join("; ")
        })?;

    let (doc, parse_errors, semantic_errors) = parser::parse_and_validate(tokens, source);
    if !parse_errors.is_empty() {
        return Err(parse_errors
            .iter()
            .map(|e| format!("{}:{}: {e}", e.span().line_start, e.span().col_start))
            .collect::<Vec<_>>()
            .join("; "));
    }
    if !semantic_errors.is_empty() {
        return Err(semantic_errors
            .iter()
            .map(|e| format!("{}:{}: {e}", e.span().line_start, e.span().col_start))
            .collect::<Vec<_>>()
            .join("; "));
    }

    doc.ok_or_else(|| "parser returned no document".to_string())
}

pub fn compile_scene_to_js(source: &str, file_path: &str) -> Result<String, String> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        return compile_scene_to_js_in_root(source, file_path, None);
    }
    #[cfg(target_arch = "wasm32")]
    {
        if !strip_scene_imports(source).0.is_empty() {
            return compile_scene_to_js_with_sources(source, file_path, &[]);
        }
        let doc = parse_scene_document(source, file_path)?;
        match doc {
            ast::Document::Scene(scene) => emit_scene_js(&scene, file_path),
            _ => Err("only .scene files are supported by this function".to_string()),
        }
    }
}

// ══════════════════════════════════════════════════════════════════════════════
// Unit tests
// ══════════════════════════════════════════════════════════════════════════════

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;
    use std::time::Duration;

    // ── helpers ────────────────────────────────────────────────────────────

    fn tmp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("dsl_test_{}", name));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn cleanup(dir: &PathBuf) {
        let _ = fs::remove_dir_all(dir);
    }

    // ═══════════════════════════════════════════════════════════════════════
    // discover_dsl_files tests (5)
    // ═══════════════════════════════════════════════════════════════════════

    #[test]
    fn test_discover_finds_scene_files() {
        let dir = tmp_dir("discover_scene_files");
        fs::write(dir.join("a.scene"), "game_scene A {}").unwrap();
        fs::write(dir.join("b.scene"), "game_scene B {}").unwrap();
        fs::write(dir.join("c.scene"), "game_scene C {}").unwrap();

        let files = discover_dsl_files(&dir);
        assert_eq!(files.len(), 3, "Should find 3 .scene files");
        assert_eq!(files[0].0, "scene");
        assert_eq!(files[1].0, "scene");
        assert_eq!(files[2].0, "scene");
        // Verify sorted order
        assert!(files[0].1.ends_with("a.scene"));
        assert!(files[1].1.ends_with("b.scene"));
        assert!(files[2].1.ends_with("c.scene"));

        cleanup(&dir);
    }

    #[test]
    fn test_discover_empty_dir() {
        let dir = tmp_dir("discover_empty");
        let files = discover_dsl_files(&dir);
        assert!(files.is_empty(), "Empty dir should return empty Vec");
        cleanup(&dir);
    }

    #[test]
    fn test_discover_nonexistent_dir() {
        let dir = PathBuf::from("/tmp/dsl_test_nonexistent_xyz123");
        let files = discover_dsl_files(&dir);
        assert!(
            files.is_empty(),
            "Nonexistent dir should return empty Vec, not panic"
        );
    }

    #[test]
    fn test_discover_skips_hidden() {
        let dir = tmp_dir("discover_hidden");
        // Create a visible directory containing a hidden .scene file
        let subdir = dir.join("visible");
        fs::create_dir_all(&subdir).unwrap();
        fs::write(subdir.join(".hidden.scene"), "game_scene Hidden {}").unwrap();
        fs::write(subdir.join("normal.scene"), "game_scene Normal {}").unwrap();

        let files = discover_dsl_files(&dir);
        assert_eq!(files.len(), 1, "Should find only 1 non-hidden .scene file");
        assert!(
            files[0].1.ends_with("normal.scene"),
            "Should be normal.scene"
        );
        cleanup(&dir);
    }

    #[test]
    fn test_discover_mixed_extensions() {
        let dir = tmp_dir("discover_mixed");
        fs::write(dir.join("intro.scene"), "game_scene Intro {}").unwrap();
        fs::write(dir.join("menu.gui"), "screen Menu {}").unwrap();
        fs::write(dir.join("dark.theme"), "@theme dark {}").unwrap();
        fs::write(dir.join("retro.style"), "@style retro {}").unwrap();
        fs::write(dir.join("readme.txt"), "not a dsl file").unwrap();

        let files = discover_dsl_files(&dir);
        assert_eq!(files.len(), 4, "Should find 4 DSL files, skip .txt");

        let exts: Vec<&str> = files.iter().map(|(ext, _)| ext.as_str()).collect();
        assert!(exts.contains(&"scene"));
        assert!(exts.contains(&"gui"));
        assert!(exts.contains(&"theme"));
        assert!(exts.contains(&"style"));
        cleanup(&dir);
    }

    // ═══════════════════════════════════════════════════════════════════════
    // content_hash tests (4)
    // ═══════════════════════════════════════════════════════════════════════

    #[test]
    fn test_content_hash_same_input() {
        let s = "Hello, world! This is a test string.\nWith multiple lines.\n";
        let h1 = content_hash(s);
        let h2 = content_hash(s);
        assert_eq!(h1, h2, "Same input should produce same hash");
    }

    #[test]
    fn test_content_hash_different_input() {
        let h1 = content_hash("alpha");
        let h2 = content_hash("beta");
        assert_ne!(h1, h2, "Different inputs should produce different hashes");
    }

    #[test]
    fn test_content_hash_empty() {
        let h = content_hash("");
        // Empty string should produce a valid u64 (no panic)
        assert!(h > 0 || h == 0, "Empty string should produce a hash");
    }

    #[test]
    fn test_content_hash_non_ascii() {
        let h = content_hash("こんにちは世界 🌍 — em dash and Unicode");
        // Non-ASCII should not panic
        assert!(h > 0 || h == 0, "Non-ASCII string should produce a hash");
    }

    // ═══════════════════════════════════════════════════════════════════════
    // compile_dsl_file tests (3)
    // ═══════════════════════════════════════════════════════════════════════

    #[test]
    fn test_compile_scene_to_js() {
        let out_dir = tmp_dir("compile_scene_js");
        let content = "\
game_scene Test {
  @storylines {
    @speaker(\"NPC\") { \"Hello\" }
  }
}";
        let result = compile_dsl_file("scene", content, "test.scene", &out_dir);
        assert!(
            result.is_ok(),
            "Compilation should succeed: {:?}",
            result.err()
        );
        if let Ok(CompileOutput::Scene { js, .. }) = result {
            assert!(
                js.contains("storyline_main"),
                "JS should contain storyline_main, got:\n{}",
                js
            );
            assert!(
                js.contains("game.showText"),
                "JS should contain game.showText, got:\n{}",
                js
            );
        } else {
            panic!("Expected Scene output");
        }
        cleanup(&out_dir);
    }

    #[test]
    fn test_compile_scene_error() {
        let out_dir = tmp_dir("compile_scene_error");
        // Completely invalid content that the lexer cannot parse
        let content = "not valid dsl content @ # $ % ^";
        let result = compile_dsl_file("scene", content, "bad.scene", &out_dir);
        assert!(result.is_err(), "Invalid DSL should produce an Err");
        assert!(
            !result.unwrap_err().is_empty(),
            "Error message should be non-empty"
        );
        cleanup(&out_dir);
    }

    #[test]
    fn test_compile_scene_with_onload_to_js() {
        let out_dir = tmp_dir("compile_scene_onload");
        let content = "\
game_scene StartTown {
  @load {
    @if (game.getFlag(\"EVENT_X\")) {
      game.setFlag(\"EVENT_Y\")
    }
  }
  @storyline(\"talkProf\") {
    @trigger(map = \"StartTown\", npc = \"Prof\")
    @speaker(\"Prof\") { \"Hello!\" }
  }
}";
        let result = compile_dsl_file("scene", content, "start.scene", &out_dir);
        assert!(
            result.is_ok(),
            "Compilation should succeed: {:?}",
            result.err()
        );
        if let Ok(CompileOutput::Scene { js, .. }) = result {
            assert!(
                js.contains("export async function StartTownOnLoad()"),
                "JS should contain StartTownOnLoad, got:\n{}",
                js
            );
            assert!(
                js.contains("export async function storyline_talkProf()"),
                "JS should contain storyline_talkProf, got:\n{}",
                js
            );
            assert!(
                js.contains("game.getFlag"),
                "JS should contain the getFlag call, got:\n{}",
                js
            );
        } else {
            panic!("Expected Scene output");
        }
        cleanup(&out_dir);
    }

    #[test]
    fn test_compile_gui_to_json() {
        let out_dir = tmp_dir("compile_gui_json");
        let content = "\
screen MainMenu {
  panel {
    text(\"Hello\") {}
  }
}";
        let result = compile_dsl_file("gui", content, "test.gui", &out_dir);
        assert!(
            result.is_ok(),
            "Compilation should succeed: {:?}",
            result.err()
        );
        if let Ok(CompileOutput::UILayout { json, .. }) = result {
            assert!(json.contains("Hello"), "JSON should contain text content");
            assert!(json.contains("\"type\""), "JSON should contain type field");
        } else {
            panic!("Expected UILayout output");
        }
        cleanup(&out_dir);
    }

    // ═══════════════════════════════════════════════════════════════════════
    // generate_embedded_module tests (2)
    // ═══════════════════════════════════════════════════════════════════════

    #[test]
    fn test_generate_one_scene() {
        let out_dir = tmp_dir("generate_one_scene");
        let scenes: Vec<(String, String, String)> = vec![(
            "intro".to_string(),
            "fake_js".to_string(),
            "intro.scene".to_string(),
        )];
        generate_embedded_module(&out_dir, &scenes, &[], &[], &[]);

        let content = fs::read_to_string(out_dir.join("embedded_scenes.rs"))
            .expect("Should write embedded_scenes.rs");
        assert!(
            content.contains("include_str!"),
            "Output should contain include_str!"
        );
        assert!(
            content.contains("SCENE_JS_0"),
            "Output should contain SCENE_JS_0"
        );
        assert!(
            content.contains("register_scene_js"),
            "Output should contain register_scene_js"
        );
        cleanup(&out_dir);
    }

    #[test]
    fn test_generate_zero_scenes() {
        let out_dir = tmp_dir("generate_zero_scenes");
        generate_embedded_module(&out_dir, &[], &[], &[], &[]);

        let content = fs::read_to_string(out_dir.join("embedded_scenes.rs"))
            .expect("Should write embedded_scenes.rs");
        // When all vecs are empty, the function uses `_registrar` as param name
        assert!(
            content.contains("_registrar"),
            "Empty output should use _registrar parameter"
        );
        assert!(
            !content.contains("include_str!"),
            "Empty output should not contain include_str!"
        );
        assert!(
            !content.contains("SCENE_JS_"),
            "Empty output should not contain SCENE_JS_"
        );
        cleanup(&out_dir);
    }

    // ═══════════════════════════════════════════════════════════════════════
    // write_if_changed tests (3)
    // ═══════════════════════════════════════════════════════════════════════

    #[test]
    fn test_write_if_changed_new_file() {
        let dir = tmp_dir("write_new_file");
        let path = dir.join("output.txt");
        let content = "hello world\n";

        write_if_changed(&path, content);
        assert!(path.exists(), "File should be created");
        let written = fs::read_to_string(&path).unwrap();
        assert_eq!(written, content, "File content should match");
        cleanup(&dir);
    }

    #[test]
    fn test_write_if_changed_same_content() {
        let dir = tmp_dir("write_same");
        let path = dir.join("output.txt");
        let content = "identical content\nsecond line\n";

        // First write
        write_if_changed(&path, content);
        let meta_before = fs::metadata(&path).unwrap();
        let modified_before = meta_before.modified().unwrap();

        // Small sleep to ensure timestamp would differ if file were rewritten
        std::thread::sleep(Duration::from_millis(10));

        // Second write with same content — should be a no-op
        write_if_changed(&path, content);
        let meta_after = fs::metadata(&path).unwrap();
        let modified_after = meta_after.modified().unwrap();

        assert_eq!(
            modified_before, modified_after,
            "File should NOT be rewritten when content is identical"
        );
        let written = fs::read_to_string(&path).unwrap();
        assert_eq!(written, content, "Content should still match");
        cleanup(&dir);
    }

    #[test]
    fn test_write_if_changed_different_content() {
        let dir = tmp_dir("write_different");
        let path = dir.join("output.txt");
        let content_a = "first version\n";
        let content_b = "second version — different!\n";

        write_if_changed(&path, content_a);
        write_if_changed(&path, content_b);

        let written = fs::read_to_string(&path).unwrap();
        assert_eq!(written, content_b, "File should contain updated content");
        cleanup(&dir);
    }

    // ═══════════════════════════════════════════════════════════════════════
    // routing table tests (5)
    // ═══════════════════════════════════════════════════════════════════════

    #[test]
    fn test_routing_table_with_npc_trigger() {
        let out_dir = tmp_dir("routing_npc");
        let content = r#"
game_scene ProfLab {
  @storyline("prof_ask") {
    @trigger(map = "ProfLab", npc = "Prof")
    @speaker("Prof") { "Hello!" }
  }
}
"#;
        let result = compile_dsl_file("scene", content, "prof_lab.scene", &out_dir);
        assert!(
            result.is_ok(),
            "Compilation should succeed: {:?}",
            result.err()
        );
        if let Ok(CompileOutput::Scene { routes, .. }) = result {
            assert_eq!(routes.len(), 1);
            assert_eq!(routes[0].map, "ProfLab");
            assert_eq!(routes[0].npc, Some("Prof".to_string()));
            assert!(!routes[0].on_enter);
            assert_eq!(routes[0].storyline, "prof_ask");
            assert_eq!(routes[0].after, None);
        }
        cleanup(&out_dir);
    }

    #[test]
    fn test_routing_table_on_enter_trigger() {
        let out_dir = tmp_dir("routing_enter");
        let content = r#"
game_scene MartScene {
  @storyline("mart_pickup") {
    @trigger(map = "CityMart", on_enter = true)
    @speaker("Clerk") { "Welcome!" }
  }
}
"#;
        let result = compile_dsl_file("scene", content, "mart.scene", &out_dir);
        assert!(
            result.is_ok(),
            "Compilation should succeed: {:?}",
            result.err()
        );
        if let Ok(CompileOutput::Scene { routes, .. }) = result {
            assert_eq!(routes.len(), 1);
            assert_eq!(routes[0].map, "CityMart");
            assert_eq!(routes[0].npc, None);
            assert!(routes[0].on_enter);
            assert_eq!(routes[0].storyline, "mart_pickup");
        }
        cleanup(&out_dir);
    }

    #[test]
    fn test_routing_table_with_after() {
        let out_dir = tmp_dir("routing_after");
        let content = r#"
game_scene RivalScene {
  @storyline("rival_fight") {
    @trigger(map = "NorthRoute", npc = "Rival", after = "prof_ask")
    @speaker("Rival") { "Let's battle!" }
  }
}
"#;
        let result = compile_dsl_file("scene", content, "rival.scene", &out_dir);
        assert!(
            result.is_ok(),
            "Compilation should succeed: {:?}",
            result.err()
        );
        if let Ok(CompileOutput::Scene { routes, .. }) = result {
            assert_eq!(routes.len(), 1);
            assert_eq!(routes[0].after, Some("prof_ask".to_string()));
        }
        cleanup(&out_dir);
    }

    #[test]
    fn test_routing_table_multiple_storylines() {
        let out_dir = tmp_dir("routing_multi");
        let content = r#"
game_scene MultiScene {
  @storyline("prof_ask") {
    @trigger(map = "ProfLab", npc = "Prof")
    @speaker("Prof") { "Hello!" }
  }
  @storyline("nurse_heal") {
    @trigger(map = "CityCenter", npc = "Nurse")
    @speaker("Nurse") { "Welcome!" }
  }
  @storyline("main") {
    @speaker("NPC") { "Legacy dialog" }
  }
}
"#;
        let result = compile_dsl_file("scene", content, "multi.scene", &out_dir);
        assert!(
            result.is_ok(),
            "Compilation should succeed: {:?}",
            result.err()
        );
        if let Ok(CompileOutput::Scene { routes, .. }) = result {
            assert_eq!(
                routes.len(),
                2,
                "Only triggered storylines should have routes"
            );
            let storylines: Vec<&str> = routes.iter().map(|r| r.storyline.as_str()).collect();
            assert!(storylines.contains(&"prof_ask"));
            assert!(storylines.contains(&"nurse_heal"));
            assert!(
                !storylines.contains(&"main"),
                "main storyline has no trigger, should be excluded"
            );
        }
        cleanup(&out_dir);
    }

    #[test]
    fn test_generate_routing_table_writes_json() {
        let out_dir = tmp_dir("routing_json");
        let routes = vec![
            RouteEntry {
                scene: None,
                map: "ProfLab".into(),
                npc: Some("Prof".into()),
                on_enter: false,
                coords: vec![],
                storyline: "prof_ask".into(),
                after: None,
                priority: None,
            },
            RouteEntry {
                scene: None,
                map: "CityMart".into(),
                npc: None,
                on_enter: true,
                coords: vec![],
                storyline: "mart_pickup".into(),
                after: Some("prof_ask".into()),
                priority: None,
            },
        ];
        generate_routing_table(&out_dir, &routes);

        let json_path = out_dir.join("storyline_routes.json");
        assert!(
            json_path.exists(),
            "storyline_routes.json should be created"
        );
        let json_str = fs::read_to_string(&json_path).unwrap();

        let parsed: serde_json::Value = serde_json::from_str(&json_str).unwrap();
        let arr = parsed["routes"].as_array().unwrap();
        assert_eq!(arr.len(), 2);

        assert_eq!(arr[0]["map"], "ProfLab");
        assert_eq!(arr[0]["npc"], "Prof");
        assert_eq!(arr[0]["storyline"], "prof_ask");
        assert!(arr[0]["after"].is_null());

        assert_eq!(arr[1]["map"], "CityMart");
        assert!(arr[1]["npc"].is_null());
        assert_eq!(arr[1]["onEnter"], true);
        assert_eq!(arr[1]["after"], "prof_ask");

        cleanup(&out_dir);
    }

    // ═══════════════════════════════════════════════════════════════════════
    // merge_search_dirs tests (3)
    // ═══════════════════════════════════════════════════════════════════════

    #[test]
    fn test_merge_search_dirs_env_first() {
        let manifest = PathBuf::from("/nonexistent_manifest_xyz");
        let dirs = merge_search_dirs(Some("/tmp/extra_a:/tmp/extra_b"), &manifest);
        assert!(dirs.len() >= 2, "Should contain the two extra dirs");
        assert_eq!(dirs[0], PathBuf::from("/tmp/extra_a"));
        assert_eq!(dirs[1], PathBuf::from("/tmp/extra_b"));
    }

    #[test]
    fn test_merge_search_dirs_skips_empty_segments() {
        let manifest = PathBuf::from("/nonexistent_manifest_xyz");
        let dirs = merge_search_dirs(Some(":/tmp/extra_a::/tmp/extra_b:"), &manifest);
        assert_eq!(dirs.len(), 2, "Empty segments should be skipped");
    }

    #[test]
    fn test_merge_search_dirs_dedup() {
        let dir = tmp_dir("merge_dedup");
        let assets = dir.join("assets");
        fs::create_dir_all(&assets).unwrap();
        // The crate-assets dir is found by find_search_dirs AND passed via env
        let extra = format!("{}", assets.display());
        let dirs = merge_search_dirs(Some(&extra), &dir);
        let count = dirs.iter().filter(|d| **d == assets).count();
        assert_eq!(count, 1, "Duplicate dirs should be removed");
        cleanup(&dir);
    }

    // ═══════════════════════════════════════════════════════════════════════
    // compile_dirs tests (5)
    // ═══════════════════════════════════════════════════════════════════════

    #[test]
    fn test_compile_dirs_mixed_content() {
        let dir = tmp_dir("compile_dirs_mixed");
        fs::write(
            dir.join("intro.scene"),
            "\
game_scene Intro {
  @storyline(\"prof_ask\") {
    @trigger(map = \"ProfLab\", npc = \"Prof\")
    @speaker(\"Prof\") { \"Hello!\" }
  }
}",
        )
        .unwrap();
        fs::write(
            dir.join("menu.gui"),
            "screen MainMenu {\n  panel {\n    text(\"Hello\") {}\n  }\n}",
        )
        .unwrap();
        fs::write(dir.join("broken.scene"), "game_scene Broken { @@bad }").unwrap();

        let report = compile_dirs(&[dir.as_path()], None);

        assert_eq!(report.scenes.len(), 1, "1 valid scene should compile");
        assert_eq!(report.ui_layouts.len(), 1, "1 gui should compile");
        assert_eq!(
            report.files.len(),
            3,
            "All 3 DSL files should be discovered"
        );
        assert_eq!(report.routes.len(), 1, "Scene should yield 1 route");
        assert_eq!(report.routes[0].storyline, "prof_ask");
        assert!(
            report.scenes[0].1.contains("storyline_prof_ask"),
            "Scene JS should contain storyline_prof_ask, got:\n{}",
            report.scenes[0].1
        );
        assert!(
            report.ui_layouts[0].1.contains("Hello"),
            "UI JSON should contain the text content"
        );
        assert_eq!(
            report.diagnostics.len(),
            1,
            "Broken file should produce 1 diagnostic: {:?}",
            report.diagnostics
        );
        assert!(report.diagnostics[0].contains("Failed to compile"));
        assert!(report.diagnostics[0].contains("broken.scene"));
        cleanup(&dir);
    }

    #[test]
    fn test_compile_dirs_no_disk_writes_when_none() {
        let dir = tmp_dir("compile_dirs_none");
        fs::write(
            dir.join("a.scene"),
            "game_scene A {\n  @storylines {\n    @speaker(\"A\") { \"hi\" }\n  }\n}",
        )
        .unwrap();

        let report = compile_dirs(&[dir.as_path()], None);
        assert_eq!(report.scenes.len(), 1);
        // Nothing may be written next to the sources
        assert!(
            !dir.join("A.js").exists(),
            "None out dir must skip all disk writes"
        );
        cleanup(&dir);
    }

    #[test]
    fn test_compile_dirs_writes_artifacts_when_some() {
        let dir = tmp_dir("compile_dirs_some_src");
        let out_dir = tmp_dir("compile_dirs_some_out");
        fs::write(
            dir.join("a.scene"),
            "game_scene A {\n  @storylines {\n    @speaker(\"A\") { \"hi\" }\n  }\n}",
        )
        .unwrap();

        let report = compile_dirs(&[dir.as_path()], Some(out_dir.as_path()));
        assert_eq!(report.scenes.len(), 1);
        let js_path = out_dir.join("A.js");
        assert!(js_path.exists(), "A.js should be written to the out dir");
        let on_disk = fs::read_to_string(&js_path).unwrap();
        assert_eq!(
            on_disk, report.scenes[0].1,
            "On-disk artifact should match the in-memory JS"
        );
        cleanup(&dir);
        cleanup(&out_dir);
    }

    #[test]
    fn test_compile_dirs_conflicts_in_diagnostics() {
        let dir = tmp_dir("compile_dirs_conflict");
        fs::write(
            dir.join("conflict.scene"),
            "\
game_scene Conflict {
  @storyline(\"prof_ask\") {
    @trigger(map = \"ProfLab\", npc = \"Prof\")
    @speaker(\"Prof\") { \"Hello!\" }
  }
  @storyline(\"rival_challenge\") {
    @trigger(map = \"ProfLab\", npc = \"Prof\")
    @speaker(\"Prof\") { \"Fight!\" }
  }
}",
        )
        .unwrap();

        let report = compile_dirs(&[dir.as_path()], None);
        assert_eq!(report.routes.len(), 2);
        assert_eq!(
            report.diagnostics.len(),
            1,
            "Conflict should produce 1 diagnostic: {:?}",
            report.diagnostics
        );
        assert!(report.diagnostics[0].contains("CONFLICT"));
        assert!(report.diagnostics[0].contains("prof_ask"));
        assert!(report.diagnostics[0].contains("rival_challenge"));
        cleanup(&dir);
    }

    #[test]
    fn test_compile_dirs_nonexistent_dir() {
        let dir = PathBuf::from("/tmp/dsl_test_compile_dirs_nonexistent_xyz123");
        let report = compile_dirs(&[dir.as_path()], None);
        assert!(report.scenes.is_empty());
        assert!(report.files.is_empty());
        assert!(report.diagnostics.is_empty(), "Should not panic or warn");
    }

    #[test]
    fn test_compile_dirs_component_prelude() {
        let dir = tmp_dir("compile_dirs_prelude");
        // Declarations-only prelude: must compile silently (no artifact, no
        // diagnostic) and seed custom component types for screen files.
        fs::write(
            dir.join("components.gui"),
            "component hp_bar {\n  current: expr required\n  max: expr required\n}",
        )
        .unwrap();
        // A screen using the custom component from the prelude: must compile
        // without "'hp_bar' is not a valid component type".
        fs::write(
            dir.join("stats.gui"),
            "screen Stats {\n  hp_bar {\n    rect = {tx: 13, ty: 3, tw: 6, th: 1}\n    current = \"{hp}\"\n    max = \"{max_hp}\"\n  }\n}",
        )
        .unwrap();

        let report = compile_dirs(&[dir.as_path()], None);
        assert_eq!(
            report.diagnostics.len(),
            0,
            "prelude + screen should compile without diagnostics: {:?}",
            report.diagnostics
        );
        assert_eq!(
            report.ui_layouts.len(),
            1,
            "only the screen yields a layout"
        );
        assert_eq!(report.ui_layouts[0].0, "Stats");
        cleanup(&dir);
    }

    // ═══════════════════════════════════════════════════════════════════════
    // compile_files tests (1)
    // ═══════════════════════════════════════════════════════════════════════

    #[test]
    fn test_compile_files_matches_compile_dirs() {
        let dir = tmp_dir("compile_files_equiv");
        fs::write(
            dir.join("intro.scene"),
            "\
game_scene Intro {
  @storyline(\"prof_ask\") {
    @trigger(map = \"ProfLab\", npc = \"Prof\")
    @speaker(\"Prof\") { \"Hello!\" }
  }
}",
        )
        .unwrap();
        fs::write(
            dir.join("menu.gui"),
            "screen MainMenu {\n  panel {\n    text(\"Hello\") {}\n  }\n}",
        )
        .unwrap();

        let disk_report = compile_dirs(&[dir.as_path()], None);

        let files: Vec<(String, String, String)> = vec![
            (
                "scene".to_string(),
                dir.join("intro.scene").to_string_lossy().into_owned(),
                fs::read_to_string(dir.join("intro.scene")).unwrap(),
            ),
            (
                "gui".to_string(),
                dir.join("menu.gui").to_string_lossy().into_owned(),
                fs::read_to_string(dir.join("menu.gui")).unwrap(),
            ),
        ];
        let mem_report = compile_files(&files, None);

        assert_eq!(mem_report.scenes, disk_report.scenes);
        assert_eq!(mem_report.ui_layouts, disk_report.ui_layouts);
        assert_eq!(mem_report.files, disk_report.files);
        assert_eq!(mem_report.diagnostics, disk_report.diagnostics);
        assert_eq!(mem_report.routes.len(), disk_report.routes.len());
        cleanup(&dir);
    }

    #[test]
    fn test_rejects_async_storyline_call_in_synchronous_expression() {
        let bad_files = vec![(
            "scene".to_string(),
            "bad.scene".to_string(),
            "\
game_scene Bad {
  @storyline(\"helper\") {
    @speaker(\"NPC\") { \"Hi!\" }
  }
  @storyline(\"main\") {
    @if (helper()) {
      @speaker(\"NPC\") { \"Nope\" }
    }
  }
}"
            .to_string(),
        )];
        let bad_report = compile_files(&bad_files, None);
        assert!(
            !bad_report.diagnostics.is_empty()
                && bad_report.diagnostics[0].contains("storyline 'helper' is async"),
            "expected async storyline in @if diagnostic, got: {:?}",
            bad_report.diagnostics
        );
    }

    #[test]
    fn test_compile_scene_to_js_resolves_sibling_storylines_and_validates_sync_calls() {
        let valid = "\
game_scene Subroutines {
  @load {
    helper()
  }
  @storyline(\"helper\") {
    @speaker(\"Guide\") { \"Helper ran!\" }
  }
  @storyline(\"main\") {
    helper()
  }
}";
        let js = compile_scene_to_js(valid, "Subroutines.scene")
            .expect("valid single-scene sibling storyline call should compile");
        assert!(
            js.contains("await storyline_helper();"),
            "compile_scene_to_js must emit `await storyline_helper();`, got:\n{js}"
        );
        assert!(
            !js.contains("game[\"helper\"]") && !js.contains("game.helper"),
            "compile_scene_to_js must not emit host method call for sibling storyline:\n{js}"
        );

        // Local or module variables named `storyline_<callee>` or `choice` must
        // preserve their exact authored variable names (so `@run` raw JS blocks
        // see the authored bindings) while mangling only the colliding generated
        // function/choice identifiers!
        let shadow_src = "\
game_scene NoShadow {
  @variables {
    choice = 5
    storyline_shared = 10
  }
  @storyline(\"shared\") {
    setFlag(\"SHARED_RAN\")
  }
  @storyline(\"help\") {
    setFlag(\"HELP_RAN\")
  }
  @storyline(\"main\") {
    storyline_help = 1
    @run {
      choice = choice + 2;
      storyline_help = storyline_help + 3;
    }
    help()
    shared()
    @choice {
      @option(\"Pick\") {
        @say(\"\") { \"{choice}:{storyline_help}:{storyline_shared}\" }
      }
    }
  }
}";
        let shadow_js =
            compile_scene_to_js(shadow_src, "NoShadow.scene").expect("shadow scene compiles");
        assert!(
            shadow_js.contains("let choice = 5;")
                && shadow_js.contains("let storyline_shared = 10;")
                && shadow_js.contains("let storyline_help = 1;")
                && shadow_js.contains("async function $fn_storyline_help()")
                && shadow_js.contains("export { $fn_storyline_help as storyline_help };")
                && shadow_js.contains("await $fn_storyline_help();")
                && shadow_js.contains("await $fn_storyline_shared();")
                && shadow_js.contains("const $choice = await game.showChoice("),
            "authored variable bindings must stay intact while colliding generated bindings are mangled:\n{shadow_js}"
        );

        let invalid_sync = "\
game_scene BadSingle {
  @storyline(\"helper\") {
    @speaker(\"Guide\") { \"Hi\" }
  }
  @storyline(\"main\") {
    @if (helper()) {
      @speaker(\"Guide\") { \"Nope\" }
    }
  }
}";
        let err = compile_scene_to_js(invalid_sync, "BadSingle.scene")
            .expect_err("compile_scene_to_js must reject async storyline call inside @if");
        assert!(
            err.contains("storyline 'helper' is async"),
            "unexpected diagnostic: {err}"
        );
    }

    #[test]
    fn imported_storyline_retains_subroutine_body_without_duplicating_trigger_routes() {
        let shared = r#"
game_scene SharedLib {
  @variables {
    owner = "SharedLib"
  }
  @storyline("trap_tile") {
    @trigger(map = "Arena", coords = [2, 3])
    @say("") { "{owner}" }
  }
  @storyline("helper_fn") {
    setFlag("HELPER_RAN")
  }
}
"#;
        let importer = r#"
@import "shared.scene"
game_scene ArenaImporter {
  @variables {
    owner = "ArenaImporter"
  }
  @storyline("local_entry") {
    @trigger(map = "Arena", on_enter = true)
    helper_fn()
  }
}
"#;
        let files = vec![
            (
                "scene".to_string(),
                "maps/Arena/a_importer.scene".to_string(),
                importer.to_string(),
            ),
            (
                "scene".to_string(),
                "maps/Arena/shared.scene".to_string(),
                shared.to_string(),
            ),
        ];
        let mut ast_scenes = Vec::new();
        let report = compile_files_with_scene_asts(&files, None, |s| ast_scenes.push(s));
        assert!(
            report.diagnostics.is_empty(),
            "unexpected diagnostics: {:?}",
            report.diagnostics
        );
        // `trap_tile` route MUST only be owned by `SharedLib`, never duplicated under `ArenaImporter`!
        let trap_routes: Vec<_> = report
            .routes
            .iter()
            .filter(|r| r.storyline == "trap_tile")
            .collect();
        assert_eq!(trap_routes.len(), 1, "routes: {:?}", report.routes);
        assert_eq!(trap_routes[0].scene.as_deref(), Some("SharedLib"));

        // Meanwhile `ArenaImporter` still compiles `helper_fn` for subroutine calls,
        // and its AST carries zero triggers on imported storylines.
        let (_, importer_js, _) = report
            .scenes
            .iter()
            .find(|(name, _, _)| name == "ArenaImporter")
            .expect("ArenaImporter compiled");
        assert!(importer_js.contains("storyline_helper_fn"));
        let importer_ast = ast_scenes
            .iter()
            .find(|s| s.name == "ArenaImporter")
            .expect("ArenaImporter AST");
        let imported_trap = importer_ast
            .storylines
            .iter()
            .find(|s| s.name == "trap_tile")
            .expect("imported storyline body retained");
        assert!(imported_trap.triggers.is_empty());
    }

    #[test]
    fn import_resolution_is_strictly_relative_and_never_steals_other_dirs_common_scene() {
        let town_common = r#"
game_scene TownCommon {
  @storyline("town_helper") { setFlag("TOWN") }
}
"#;
        let forest_common = r#"
game_scene ForestCommon {
  @storyline("forest_helper") { setFlag("FOREST") }
}
"#;
        // `maps/Cave/script.scene` asks for sibling `"common.scene"`, which does NOT exist
        // under `maps/Cave/`. It must fail deterministically rather than grabbing `Town` or `Forest`!
        let cave_missing = r#"
@import "common.scene"
game_scene Cave {
  @storyline("enter") { town_helper() }
}
"#;
        let files = vec![
            (
                "scene".to_string(),
                "maps/Town/common.scene".to_string(),
                town_common.to_string(),
            ),
            (
                "scene".to_string(),
                "maps/Forest/common.scene".to_string(),
                forest_common.to_string(),
            ),
            (
                "scene".to_string(),
                "maps/Cave/script.scene".to_string(),
                cave_missing.to_string(),
            ),
        ];
        let report = compile_files(&files, None);
        assert_eq!(report.diagnostics.len(), 1, "{:?}", report.diagnostics);
        assert!(
            report.diagnostics[0]
                .contains("@import \"common.scene\" not found (from maps/Cave/script.scene)"),
            "expected missing relative import error, got: {:?}",
            report.diagnostics
        );

        // Explicit `../Forest/common.scene` resolves cleanly, while escaping above root is rejected.
        let valid_parent_rel = r#"
@import "../Forest/common.scene" // relative parent traversal
game_scene CaveValid {
  @storyline("enter") { forest_helper() }
}
"#;
        let escape_root = r#"
@import "../../../outside.scene"
game_scene CaveEscape {
  @storyline("enter") { setFlag("X") }
}
"#;
        let report2 = compile_files(
            &[
                (
                    "scene".to_string(),
                    "maps/Forest/common.scene".to_string(),
                    forest_common.to_string(),
                ),
                (
                    "scene".to_string(),
                    "maps/Cave/valid.scene".to_string(),
                    valid_parent_rel.to_string(),
                ),
                (
                    "scene".to_string(),
                    "maps/Cave/escape.scene".to_string(),
                    escape_root.to_string(),
                ),
            ],
            None,
        );
        assert!(
            report2.scenes.iter().any(|(n, _, _)| n == "CaveValid"),
            "explicit ../Forest/common.scene must compile: {:?}",
            report2.diagnostics
        );
        assert_eq!(report2.diagnostics.len(), 1, "{:?}", report2.diagnostics);
        assert!(report2.diagnostics[0].contains("../../../outside.scene"));
    }

    #[test]
    fn diamond_imports_deduplicate_shared_variables_and_storylines_while_detecting_conflicts() {
        let common = r#"
game_scene Common {
  @variables {
    greeting = "Moonlight"
  }
  @storyline("shared_bless") {
    setFlag("BLESSED")
  }
}
"#;
        let branch_a = r#"
@import "common.scene"
game_scene BranchA {
  @variables {
    tagA = "A"
  }
  @storyline("step_a") {
    shared_bless()
  }
}
"#;
        let branch_b = r#"
@import "common.scene"
game_scene BranchB {
  @variables {
    tagB = "B"
  }
  @storyline("step_b") {
    shared_bless()
  }
}
"#;
        let diamond_root = r#"
@import "a.scene"
@import "b.scene"
game_scene DiamondRoot {
  @storyline("run_both") {
    step_a()
    step_b()
    @say("") { "{greeting} {tagA}/{tagB}" }
  }
}
"#;
        let mut asts = Vec::new();
        let report = compile_files_with_scene_asts(
            &[
                (
                    "scene".to_string(),
                    "maps/Town/common.scene".to_string(),
                    common.to_string(),
                ),
                (
                    "scene".to_string(),
                    "maps/Town/a.scene".to_string(),
                    branch_a.to_string(),
                ),
                (
                    "scene".to_string(),
                    "maps/Town/b.scene".to_string(),
                    branch_b.to_string(),
                ),
                (
                    "scene".to_string(),
                    "maps/Town/main.scene".to_string(),
                    diamond_root.to_string(),
                ),
            ],
            None,
            |s| asts.push(s),
        );
        assert!(
            report.diagnostics.is_empty(),
            "diamond @import must compile without errors: {:?}",
            report.diagnostics
        );
        let (_, root_js, _) = report
            .scenes
            .iter()
            .find(|(n, _, _)| n == "DiamondRoot")
            .expect("DiamondRoot compiled");
        assert_eq!(
            root_js.matches("let greeting =").count(),
            1,
            "shared diamond variable must be emitted once in JS:\n{root_js}"
        );
        assert_eq!(
            root_js
                .matches("async function storyline_shared_bless")
                .count(),
            1,
            "shared diamond storyline must be emitted once in JS:\n{root_js}"
        );
        let root_ast = asts
            .iter()
            .find(|s| s.name == "DiamondRoot")
            .expect("DiamondRoot AST");
        assert_eq!(
            root_ast
                .variables
                .as_ref()
                .unwrap()
                .decls
                .iter()
                .filter(|d| d.name == "greeting")
                .count(),
            1
        );
        assert_eq!(
            root_ast
                .storylines
                .iter()
                .filter(|s| s.name == "shared_bless")
                .count(),
            1
        );

        // Conflicting variable names across two distinct imported files must fail compilation.
        let conflict_b_var = r#"
game_scene ConflictB {
  @variables {
    tagA = "conflicting"
  }
}
"#;
        let var_conflict_report = compile_files(
            &[
                (
                    "scene".to_string(),
                    "maps/Town/common.scene".to_string(),
                    common.to_string(),
                ),
                (
                    "scene".to_string(),
                    "maps/Town/a.scene".to_string(),
                    branch_a.to_string(),
                ),
                (
                    "scene".to_string(),
                    "maps/Town/b.scene".to_string(),
                    conflict_b_var.to_string(),
                ),
                (
                    "scene".to_string(),
                    "maps/Town/main.scene".to_string(),
                    "@import \"a.scene\"\n@import \"b.scene\"\ngame_scene Root { @storyline(\"s\") { setFlag(\"X\") } }\n"
                        .to_string(),
                ),
            ],
            None,
        );
        assert!(
            var_conflict_report
                .diagnostics
                .iter()
                .any(|d| d.contains("conflicting @import variable 'tagA'")),
            "expected variable conflict diagnostic, got: {:?}",
            var_conflict_report.diagnostics
        );

        // Conflicting storyline names across two distinct imported files must also fail compilation.
        let conflict_b_story = r#"
game_scene ConflictBStory {
  @storyline("step_a") {
    setFlag("CONFLICT")
  }
}
"#;
        let story_conflict_report = compile_files(
            &[
                (
                    "scene".to_string(),
                    "maps/Town/common.scene".to_string(),
                    common.to_string(),
                ),
                (
                    "scene".to_string(),
                    "maps/Town/a.scene".to_string(),
                    branch_a.to_string(),
                ),
                (
                    "scene".to_string(),
                    "maps/Town/b.scene".to_string(),
                    conflict_b_story.to_string(),
                ),
                (
                    "scene".to_string(),
                    "maps/Town/main.scene".to_string(),
                    "@import \"a.scene\"\n@import \"b.scene\"\ngame_scene Root { @storyline(\"s\") { step_a() } }\n"
                        .to_string(),
                ),
            ],
            None,
        );
        assert!(
            story_conflict_report
                .diagnostics
                .iter()
                .any(|d| d.contains("conflicting @import storyline 'step_a'")),
            "expected storyline conflict diagnostic, got: {:?}",
            story_conflict_report.diagnostics
        );
        assert!(
            report.imported_storylines.contains(&(
                "DiamondRoot".to_string(),
                "shared_bless".to_string(),
                "Common".to_string()
            )),
            "imported_storylines must preserve original declaring scene provenance: {:?}",
            report.imported_storylines
        );
    }

    #[test]
    fn commented_and_string_literal_imports_are_ignored_while_preserving_line_numbers() {
        let helper = r#"
game_scene Helper {
  @storyline("real_helper") { setFlag("REAL") }
}
"#;
        let main_with_comments = r#"/*
@import "nonexistent_in_block_comment.scene"
*/
// @import "nonexistent_in_line_comment.scene"
/* inline comment */ @import "helper.scene" // trailing comment

game_scene CommentedImports {
  @storyline("entry") {
    real_helper()
    @say("Guide") {
      "@import \"nonexistent_in_string.scene\""
    }
  }
}
"#;
        let report = compile_files(
            &[
                (
                    "scene".to_string(),
                    "maps/Town/helper.scene".to_string(),
                    helper.to_string(),
                ),
                (
                    "scene".to_string(),
                    "maps/Town/script.scene".to_string(),
                    main_with_comments.to_string(),
                ),
            ],
            None,
        );
        assert!(
            report.diagnostics.is_empty(),
            "commented-out and string-literal @import lines must be ignored: {:?}",
            report.diagnostics
        );
        assert!(report
            .scenes
            .iter()
            .any(|(n, _, _)| n == "CommentedImports"));
    }

    #[test]
    fn draft_compile_scene_to_js_resolves_imports_from_memory_sources_and_vertical_slice_disk() {
        // 1. In-memory WASM/editor path (`compile_scene_to_js_with_sources`):
        let sources = vec![(
            "data/maps/Hometown/common.scene".to_string(),
            "game_scene Common {\n  @storyline(\"shared_inn\") { heal() }\n}\n".to_string(),
        )];
        let draft = "@import \"common.scene\"\ngame_scene Hometown {\n  @storyline(\"rest\") { shared_inn() }\n}\n";
        let js =
            compile_scene_to_js_with_sources(draft, "data/maps/Hometown/script.scene", &sources)
                .expect("compile_scene_to_js_with_sources must resolve @import");
        assert!(js.contains("storyline_shared_inn"));
        assert!(js.contains("await storyline_shared_inn()"));

        // 2. Disk single-file draft path (`compile_scene_to_js` / `scene_check` on vertical-slice):
        let vs_hometown = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/vertical-slice/data/maps/Hometown/script.scene");
        let vs_src =
            fs::read_to_string(&vs_hometown).expect("read vertical-slice Hometown/script.scene");
        let vs_js = compile_scene_to_js(&vs_src, &vs_hometown.to_string_lossy()).expect(
            "compile_scene_to_js must compile vertical-slice Hometown/script.scene with @import",
        );
        assert!(vs_js.contains("storyline_shared_inn"));

        // 3. Public single-file `compile_dsl_file` API also resolves `@import` on disk
        //    AND rejects `..` traversals escaping the enclosing project root!
        let single_out = tmp_dir("single_compile_dsl_file_imports");
        let single_compiled = compile_dsl_file(
            "scene",
            &vs_src,
            &vs_hometown.to_string_lossy(),
            &single_out,
        )
        .expect("compile_dsl_file must compile vertical-slice Hometown/script.scene with @import");
        match single_compiled {
            CompileOutput::Scene {
                name,
                js,
                imported_storylines,
                ..
            } => {
                assert_eq!(name, "Hometown");
                assert!(js.contains("storyline_shared_inn"));
                assert!(!imported_storylines.is_empty());
                assert!(single_out.join("Hometown.js").is_file());
            }
            other => panic!("expected Scene output, got {other:?}"),
        }
        let escape_src =
            "@import \"../../../../vertical-slice/data/maps/Hometown/common.scene\"\ngame_scene Esc {\n  @storylines { shared_inn() }\n}\n";
        let escape_err = compile_dsl_file(
            "scene",
            escape_src,
            &vs_hometown.to_string_lossy(),
            &single_out,
        )
        .expect_err("compile_dsl_file must reject @import traversing above project root");
        assert!(escape_err.contains("not found"), "got: {escape_err}");
        cleanup(&single_out);
    }

    #[test]
    fn theme_and_style_files_compile_with_trailing_comments_and_trailing_newlines() {
        for (ext, body) in [
            (
                "theme",
                "@theme default {\n  bg_color = \"#10141c\"\n}\n// trailing theme comment without final newline",
            ),
            (
                "theme",
                "@theme default {\n  bg_color = \"#10141c\"\n}\n// trailing theme comment with final newline\n",
            ),
            (
                "style",
                "@style card {\n  padding = 6\n}\n// trailing style comment without final newline",
            ),
            (
                "style",
                "@style card {\n  padding = 6\n}\n\n",
            ),
        ] {
            let report = compile_files(
                &[(
                    ext.to_string(),
                    format!("assets/ui/test.{ext}"),
                    body.to_string(),
                )],
                None,
            );
            assert!(
                report.diagnostics.is_empty(),
                ".{ext} with trailing comment/newline must compile cleanly, got: {:?}",
                report.diagnostics
            );
        }
    }

    #[test]
    fn disk_draft_compile_restricts_imports_to_manifest_configured_dsl_roots() {
        let dir = std::env::temp_dir().join(format!(
            "dotzuki_dsl_roots_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(dir.join("assets/scenes")).unwrap();
        fs::create_dir_all(dir.join("data/maps/Town")).unwrap();
        fs::create_dir_all(dir.join("scratch")).unwrap();

        fs::write(
            dir.join(".dotzuki-editor.json"),
            r#"{
              "name": "ImportRootsTest",
              "dataRoot": "data",
              "activities": [
                { "id": "story", "type": "story", "enabled": true, "config": { "scenesDir": "maps" } }
              ],
              "game": { "scenesDir": "assets/scenes" }
            }"#,
        )
        .unwrap();
        fs::write(
            dir.join("assets/scenes/shared.scene"),
            "game_scene Shared {\n  @storyline(\"from_shared\") { heal() }\n}\n",
        )
        .unwrap();
        fs::write(
            dir.join("scratch/untracked.scene"),
            "game_scene Untracked {\n  @storyline(\"from_scratch\") { heal() }\n}\n",
        )
        .unwrap();

        let target = dir.join("data/maps/Town/script.scene");
        let valid_draft = "@import \"../../../assets/scenes/shared.scene\"\ngame_scene Town {\n  @storyline(\"s\") { from_shared() }\n}\n";
        let invalid_draft = "@import \"../../../scratch/untracked.scene\"\ngame_scene Town {\n  @storyline(\"s\") { from_scratch() }\n}\n";

        let ok_js = compile_scene_to_js(valid_draft, &target.to_string_lossy());
        assert!(
            ok_js.is_ok(),
            "import from configured game.scenesDir must succeed: {:?}",
            ok_js.err()
        );

        let err = compile_scene_to_js(invalid_draft, &target.to_string_lossy())
            .expect_err("import from unconfigured scratch/ directory must be rejected");
        assert!(
            err.contains("not found"),
            "expected not-found error for unconfigured scratch import, got: {err}"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn overriding_imported_variables_preserves_initializer_dependency_order_and_rejects_cycles() {
        let common = r#"game_scene Common {
  @variables {
    base = 10
    cost = base * 2
  }
}
"#;
        let importer = r#"@import "common.scene"
game_scene Shop {
  @variables {
    bonus = 5
    base = 20 + bonus
    final_price = cost + 3
  }
  @storylines {
    @if (final_price == 53) {
      @say("Clerk") { "{final_price}" }
    }
  }
}
"#;
        let sources = vec![("maps/Town/common.scene".to_string(), common.to_string())];
        let ast = compile_scene_to_ast_with_sources(importer, "maps/Town/script.scene", &sources)
            .expect("overriding imported base variable with local dependency must compile");
        let names: Vec<&str> = ast
            .variables
            .as_ref()
            .unwrap()
            .decls
            .iter()
            .map(|d| d.name.as_str())
            .collect();
        assert_eq!(
            names,
            vec!["bonus", "base", "cost", "final_price"],
            "merged @variables must respect initializer dependencies across overrides"
        );

        // Execute through the native AST interpreter to confirm `final_price` evaluates to 53!
        struct DummyHost;
        impl crate::interpreter::ScriptHost for DummyHost {
            fn call(
                &mut self,
                name: &str,
                args: &[crate::interpreter::Value],
            ) -> Result<crate::interpreter::HostCall, String> {
                if let Some(cmd) = crate::core_host::dispatch_core_async(name, args)? {
                    return Ok(crate::interpreter::HostCall::Command(cmd));
                }
                Err(format!("unexpected call {name}"))
            }
        }
        let mut interp = crate::interpreter::Interpreter::new(DummyHost);
        interp
            .load_scene_function(
                &ast.storylines[0].statements,
                &ast.variables.as_ref().unwrap().decls,
            )
            .expect("native interpreter must initialize merged variables without error");
        let cmd = interp.tick().expect("tick must succeed");
        assert_eq!(
            cmd,
            Some(dotzuki_engine_script::command::ScriptCommand::ShowText {
                text: "Clerk: 53".to_string()
            })
        );

        // Circular override (`base = cost + 1` while `cost = base * 2`) must fail compilation cleanly.
        let cyclic_importer = r#"@import "common.scene"
game_scene BadShop {
  @variables {
    base = cost + 1
  }
  @storylines {
    heal()
  }
}
"#;
        let cyc_err =
            compile_scene_to_ast_with_sources(cyclic_importer, "maps/Town/script.scene", &sources)
                .expect_err("circular @variables override must be rejected at compile time");
        assert!(
            cyc_err.contains("circular @variables"),
            "expected circular @variables diagnostic, got: {cyc_err}"
        );
    }

    #[test]
    fn transitive_import_overrides_propagate_cleanly_while_asymmetric_diamonds_still_conflict() {
        // Base `a.scene` defines `tax`, `total`, `greet`, and `untouched`.
        let scene_a = r#"game_scene BaseA {
  @variables {
    tax = 5
    total = 10 + tax
  }
  @storyline("greet") {
    @say("A") { "from A {total}" }
  }
  @storyline("untouched") {
    @say("A") { "shared untouched" }
  }
}
"#;
        // Intermediate `b.scene` imports `a.scene` and overrides BOTH `tax` and `greet`.
        let scene_b = r#"@import "a.scene"
game_scene MidB {
  @variables {
    tax = 2
  }
  @storyline("greet") {
    @say("B") { "from B {total}" }
  }
}
"#;
        // Pass-through `raw.scene` imports `a.scene` without overriding `greet` or `tax`.
        let scene_raw = r#"@import "a.scene"
game_scene RawPass {
  @storyline("extra") {
    heal()
  }
}
"#;
        // Leaf `c.scene` imports ONLY `b.scene`: must inherit `B`'s overridden `tax = 2`
        // (`total == 12`) and `B`'s overridden `greet`, plus `A`'s `untouched`, with zero conflict!
        let scene_c = r#"@import "b.scene"
game_scene LeafC {
  @storyline("entry") {
    greet()
    untouched()
  }
}
"#;
        // Diamond `e.scene` imports BOTH `b.scene` and `c.scene`: both branches carry `B`'s
        // effective `tax`/`greet` origin and `A`'s `untouched` origin, so diamond dedup succeeds!
        let scene_e = r#"@import "b.scene"
@import "c.scene"
game_scene DiamondE {
  @storyline("run_e") {
    greet()
  }
}
"#;
        // Asymmetric diamond `d.scene` imports BOTH `b.scene` (overrode `greet`) and `raw.scene`
        // (kept `A`'s `greet`) without locally overriding `greet`: MUST report a conflict!
        let scene_d_story_conflict = r#"@import "b.scene"
@import "raw.scene"
game_scene ConflictD {
  @variables {
    tax = 9
  }
  @storyline("run_d") {
    greet()
  }
}
"#;
        let scene_d_var_conflict = r#"@import "b.scene"
@import "raw.scene"
game_scene VarConflictD {
  @storyline("greet") {
    @say("D") { "resolved greet" }
  }
}
"#;

        let sources = vec![
            ("scenes/a.scene".to_string(), scene_a.to_string()),
            ("scenes/b.scene".to_string(), scene_b.to_string()),
            ("scenes/raw.scene".to_string(), scene_raw.to_string()),
            ("scenes/c.scene".to_string(), scene_c.to_string()),
        ];

        let ast_c = compile_scene_to_ast_with_sources(scene_c, "scenes/c.scene", &sources)
            .expect("C -> B -> A transitive override must compile without conflict");
        let ast_e = compile_scene_to_ast_with_sources(scene_e, "scenes/e.scene", &sources)
            .expect("diamond rooted at overriding scene B must deduplicate cleanly");
        assert!(
            ast_e.storylines.iter().any(|s| s.name == "greet"),
            "DiamondE must inherit overridden greet storyline"
        );

        // Execute `LeafC::entry` in the native AST interpreter to confirm `B`'s `greet`
        // body AND `B`'s `tax = 2` (`total = 12`) are what actually run!
        struct DummyHost;
        impl crate::interpreter::ScriptHost for DummyHost {
            fn call(
                &mut self,
                name: &str,
                args: &[crate::interpreter::Value],
            ) -> Result<crate::interpreter::HostCall, String> {
                if let Some(cmd) = crate::core_host::dispatch_core_async(name, args)? {
                    return Ok(crate::interpreter::HostCall::Command(cmd));
                }
                Err(format!("unexpected call {name}"))
            }
        }
        let mut interp = crate::interpreter::Interpreter::new(DummyHost);
        for st in &ast_c.storylines {
            interp.register_function(st.name.clone(), st.statements.clone());
        }
        let entry_body = &ast_c
            .storylines
            .iter()
            .find(|s| s.name == "entry")
            .unwrap()
            .statements;
        interp
            .load_scene_function(entry_body, &ast_c.variables.as_ref().unwrap().decls)
            .expect("LeafC variables must initialize cleanly");
        let first_cmd = interp.tick().expect("first tick must succeed");
        assert_eq!(
            first_cmd,
            Some(dotzuki_engine_script::command::ScriptCommand::ShowText {
                text: "B: from B 12".to_string()
            }),
            "LeafC must execute MidB's overridden greet storyline with total = 12"
        );

        // Also verify batch `compile_files` records provenance (`declaring_scene == "MidB"` for `greet`,
        // `"BaseA"` for `untouched`) and rejects asymmetric diamonds!
        let batch_ok = compile_files(
            &[
                ("scene".into(), "scenes/a.scene".into(), scene_a.into()),
                ("scene".into(), "scenes/b.scene".into(), scene_b.into()),
                ("scene".into(), "scenes/c.scene".into(), scene_c.into()),
            ],
            None,
        );
        assert!(
            batch_ok.diagnostics.is_empty(),
            "compile_files on C -> B -> A must have zero diagnostics: {:?}",
            batch_ok.diagnostics
        );
        assert!(
            batch_ok
                .imported_storylines
                .contains(&("LeafC".into(), "greet".into(), "MidB".into())),
            "LeafC::greet provenance must point to overriding scene MidB, got: {:?}",
            batch_ok.imported_storylines
        );
        assert!(
            batch_ok.imported_storylines.contains(&(
                "LeafC".into(),
                "untouched".into(),
                "BaseA".into()
            )),
            "LeafC::untouched provenance must point to BaseA, got: {:?}",
            batch_ok.imported_storylines
        );

        let err_story =
            compile_scene_to_ast_with_sources(scene_d_story_conflict, "scenes/d.scene", &sources)
                .expect_err(
                    "asymmetric storyline diamond (B overrode greet, RawPass kept A) must conflict",
                );
        assert!(
            err_story.contains("conflicting @import storyline 'greet'"),
            "expected conflicting @import storyline 'greet', got: {err_story}"
        );

        let err_var =
            compile_scene_to_ast_with_sources(scene_d_var_conflict, "scenes/d_var.scene", &sources)
                .expect_err(
                    "asymmetric variable diamond (B overrode tax, RawPass kept A) must conflict",
                );
        assert!(
            err_var.contains("conflicting @import variable 'tax'"),
            "expected conflicting @import variable 'tax', got: {err_var}"
        );
    }

    #[test]
    fn imported_scenes_emit_embedded_ui_theme_style_atlas_assets_and_reject_singleton_var_self_refs(
    ) {
        let out_dir = tmp_dir("import_scene_assets_and_singleton_var");

        // 1. Single-variable merged self-reference (`score = score + 1` overriding imported `score = 1`)
        //    must fail compilation with the circular `@variables` diagnostic!
        let single_base = "game_scene SingleBase {\n  @variables {\n    score = 1\n  }\n}\n";
        let single_override = "@import \"single_base.scene\"\ngame_scene SingleChild {\n  @variables {\n    score = score + 1\n  }\n  @storylines {\n    heal()\n  }\n}\n";
        let single_err = compile_scene_to_ast_with_sources(
            single_override,
            "scenes/child.scene",
            &[(
                "scenes/single_base.scene".to_string(),
                single_base.to_string(),
            )],
        )
        .expect_err("singleton self-referencing @variables override must be rejected");
        assert!(
            single_err.contains("circular @variables initializer dependency involving 'score'"),
            "expected circular @variables diagnostic for singleton override, got: {single_err}"
        );

        // 2. Scene with real `@import` (plus custom component prelude, `ui`, `@theme`, `@style`, `@atlas`)
        //    AND a sibling scene with `// @import` in a comment MUST both emit all embedded asset files!
        let components_gui =
            "component hp_bar {\n  current: expr required\n  max: expr required\n}\n";
        let shared_scene =
            "game_scene SharedLib {\n  @storyline(\"shared_ping\") {\n    heal()\n  }\n}\n";
        let rich_importing_scene = r##"@import "shared.scene"
game_scene RichHub {
  @theme hub_dark {
    bg_color = "#112233"
  }
  @style card {
    padding = 4
  }
  @atlas "icons" {
    source = "gfx/icons.png"
    regions = {
      star = [0, 0, 16, 16]
    }
  }
  ui {
    hp_bar {
      rect = {tx: 0, ty: 0, tw: 6, th: 1}
      current = "10"
      max = "20"
    }
  }
  @storyline("enter") {
    shared_ping()
  }
}
"##;
        let commented_import_scene = r##"// Note: no top-level @import directive here
game_scene CommentedScene {
  @style badge {
    padding = 2
  }
  ui {
    hp_bar {
      rect = {tx: 1, ty: 1, tw: 4, th: 1}
      current = "5"
      max = "10"
    }
  }
  @storylines {
    heal()
  }
}
"##;
        let report = compile_files(
            &[
                (
                    "gui".into(),
                    "ui/components.gui".into(),
                    components_gui.into(),
                ),
                (
                    "scene".into(),
                    "scenes/shared.scene".into(),
                    shared_scene.into(),
                ),
                (
                    "scene".into(),
                    "scenes/hub.scene".into(),
                    rich_importing_scene.into(),
                ),
                (
                    "scene".into(),
                    "scenes/commented.scene".into(),
                    commented_import_scene.into(),
                ),
            ],
            Some(&out_dir),
        );
        assert!(
            report.diagnostics.is_empty(),
            "compiling rich importing scene with component prelude must have zero diagnostics: {:?}",
            report.diagnostics
        );
        for expected in [
            "RichHub.js",
            "RichHub_ui.json",
            "RichHub_theme_0.json",
            "RichHub_styles.json",
            "RichHub_atlas_0.json",
            "CommentedScene.js",
            "CommentedScene_ui.json",
            "CommentedScene_styles.json",
        ] {
            assert!(
                out_dir.join(expected).is_file(),
                "expected generated artifact {} in {}",
                expected,
                out_dir.display()
            );
        }

        cleanup(&out_dir);
    }

    #[test]
    fn disk_import_cache_reads_only_referenced_imports_once_across_batch() {
        let proj = tmp_dir("disk_import_cache_batch_o_n");
        fs::create_dir_all(proj.join("assets/scenes")).unwrap();
        fs::create_dir_all(proj.join("data/maps/shared")).unwrap();
        fs::write(
            proj.join(".dotzuki-editor.json"),
            r#"{
              "name": "BatchImportPerf",
              "dataRoot": "data",
              "activities": [
                { "id": "story", "type": "story", "enabled": true, "config": { "scenesDir": "maps" } }
              ],
              "game": { "scenesDir": "assets/scenes" }
            }"#,
        )
        .unwrap();

        // Write 20 unreferenced `.scene` files under `assets/scenes` (including broken syntax
        // to prove unreferenced sibling scenes are never scanned or parsed!).
        for i in 0..20 {
            fs::write(
                proj.join(format!("assets/scenes/unreferenced_{i:02}.scene")),
                "@@@ UNREFERENCED BROKEN SCENE THAT MUST NOT BE READ @@@",
            )
            .unwrap();
        }

        fs::write(
            proj.join("data/maps/shared/leaf.scene"),
            "game_scene Leaf {\n  @storyline(\"leaf_fn\") { heal() }\n}\n",
        )
        .unwrap();
        fs::write(
            proj.join("data/maps/shared/common.scene"),
            "@import \"leaf.scene\"\ngame_scene Common {\n  @storyline(\"common_fn\") { leaf_fn() }\n}\n",
        )
        .unwrap();

        let mut map_paths = Vec::new();
        for i in 0..25 {
            let map_dir = proj.join(format!("data/maps/Map{i:02}"));
            fs::create_dir_all(&map_dir).unwrap();
            let src = format!(
                "@import \"../shared/common.scene\"\ngame_scene Map{i:02} {{\n  @storylines {{ common_fn() }}\n}}\n"
            );
            let p = map_dir.join("script.scene");
            fs::write(&p, &src).unwrap();
            map_paths.push((p, src));
        }

        let mut cache = DiskImportCache::default();
        for (p, src) in &map_paths {
            let (scene, deps) =
                compile_scene_to_ast_with_disk_cache(src, &p.to_string_lossy(), None, &mut cache)
                    .expect("map importing shared chain must compile");
            assert_eq!(deps.len(), 2, "must record common.scene and leaf.scene");
            assert!(scene.storylines.iter().any(|s| s.name == "common_fn"));
            assert!(scene.storylines.iter().any(|s| s.name == "leaf_fn"));
        }
        assert_eq!(
            cache.disk_reads, 2,
            "25 importing scenes sharing common.scene -> leaf.scene must read those 2 files once total, got {}",
            cache.disk_reads
        );

        cleanup(&proj);
    }
}
