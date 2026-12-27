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

