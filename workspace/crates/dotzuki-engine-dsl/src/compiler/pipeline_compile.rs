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

