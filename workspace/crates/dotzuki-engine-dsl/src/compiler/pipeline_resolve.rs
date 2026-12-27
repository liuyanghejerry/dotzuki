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

