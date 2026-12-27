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

