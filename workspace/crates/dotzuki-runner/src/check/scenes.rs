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

