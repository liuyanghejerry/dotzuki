fn dispatch_tool(name: &str, args: &Value, default_project: &Path) -> Value {
    match dispatch_tool_inner(name, args, default_project) {
        Ok(res) => res,
        Err(e) => tool_err(format!("{e:#}")),
    }
}

fn dispatch_tool_inner(name: &str, args: &Value, default_project: &Path) -> Result<Value> {
    let (root, manifest) = resolve_project_root(args, default_project)?;

    match name {
        "project_overview" => {
            let schemas = check::extract_rich_tables(&manifest);
            let tables: Vec<Value> = schemas
                .iter()
                .map(|t| {
                    let count = resolve_data_dir(&root, &manifest, &t.dir)
                        .ok()
                        .and_then(|dir| fs::read_dir(dir).ok())
                        .map(|it| {
                            it.flatten()
                                .filter(|e| {
                                    e.path().extension().and_then(|x| x.to_str()) == Some("json")
                                })
                                .count()
                        })
                        .unwrap_or(0);
                    let fields: Vec<Value> = t
                        .fields
                        .iter()
                        .map(|f| {
                            json!({
                                "key": f.key,
                                "type": f.field_type,
                                "required": f.required
                            })
                        })
                        .collect();
                    json!({
                        "id": t.id,
                        "dir": t.dir,
                        "record_count": count,
                        "fields": fields
                    })
                })
                .collect();

            let mut maps = Vec::new();
            if let Ok(maps_dir) = maps_dir_for(&root, &manifest) {
                if let Ok(entries) = fs::read_dir(&maps_dir) {
                    let mut dirs: Vec<PathBuf> = entries
                        .flatten()
                        .map(|e| e.path())
                        .filter(|p| p.is_dir() && ensure_within_base(&root, p, "map").is_ok())
                        .collect();
                    dirs.sort();
                    for d in dirs {
                        let id = d
                            .file_name()
                            .map(|s| s.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        let tmx_path = d.join("map.tmx.json");
                        let (w, h) = fs::read_to_string(&tmx_path)
                            .ok()
                            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
                            .map(|v| {
                                (
                                    v.get("width").and_then(Value::as_i64).unwrap_or(0),
                                    v.get("height").and_then(Value::as_i64).unwrap_or(0),
                                )
                            })
                            .unwrap_or((0, 0));
                        maps.push(json!({
                            "id": id,
                            "has_tmx": tmx_path.is_file(),
                            "width": w,
                            "height": h,
                            "has_objects": d.join(OBJECTS_SIDECAR).is_file() || d.join(LEGACY_SIDECAR).is_file(),
                            "has_script": d.join("script.scene").is_file(),
                        }));
                    }
                }
            }

            let scenes = collect_project_scenes(&root, &manifest);
            let rules_summary = match rules_path_for(&root, &manifest) {
                Ok(rules_path) if rules_path.is_file() => {
                    match fs::read_to_string(&rules_path)
                        .ok()
                        .and_then(|t| dotzuki_rules::Ruleset::from_ron(&t).ok())
                    {
                        Some(rs) => json!({
                            "exists": true,
                            "path": rules_path.strip_prefix(&root).unwrap_or(&rules_path).display().to_string(),
                            "types": rs.types,
                            "stats": rs.stats,
                            "resources": rs.resources,
                            "type_chart_edges": rs.type_chart.len(),
                            "effect_ids": rs.effects.iter().map(|e| &e.id).collect::<Vec<_>>(),
                        }),
                        None => json!({
                            "exists": true,
                            "path": rules_path.strip_prefix(&root).unwrap_or(&rules_path).display().to_string(),
                            "parse_error": true
                        }),
                    }
                }
                _ => json!({ "exists": false }),
            };

            Ok(text_ok(json!({
                "name": manifest.name,
                "project_root": root.display().to_string(),
                "data_root": manifest.data_root,
                "gfx_root": manifest.gfx_root,
                "activities": manifest.activities.iter().map(|a| json!({ "id": a.id, "type": a.kind, "enabled": a.enabled })).collect::<Vec<_>>(),
                "game": manifest.game,
                "battle": manifest.battle,
                "shop": manifest.shop,
                "tables": tables,
                "maps": maps,
                "scenes": scenes,
                "rules": rules_summary,
            })))
        }

        "check_project" => {
            let strict = args.get("strict").and_then(Value::as_bool).unwrap_or(false);
            let diags = check::diagnose_with_options(&root, strict)?;
            Ok(text_ok(serde_json::to_value(diags.to_json_summary())?))
        }

        "list_records" => {
            let table_id = args
                .get("table")
                .and_then(Value::as_str)
                .context("'table' is required")?;
            let schemas = check::extract_rich_tables(&manifest);
            let schema = schemas
                .iter()
                .find(|t| t.id == table_id)
                .with_context(|| format!("unknown data table '{table_id}'"))?;
            let dir = resolve_data_dir(&root, &manifest, &schema.dir)?;
            let mut records = Vec::new();
            if dir.is_dir() {
                let mut files: Vec<PathBuf> = fs::read_dir(&dir)?
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| {
                        p.extension().and_then(|x| x.to_str()) == Some("json")
                            && ensure_within_base(&dir, p, "record file").is_ok()
                    })
                    .collect();
                files.sort();
                for f in files {
                    let id = f
                        .file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let val: Value = serde_json::from_str(&fs::read_to_string(&f)?)
                        .unwrap_or_else(|e| json!({ "_parse_error": e.to_string() }));
                    records.push(json!({ "id": id, "record": val }));
                }
            }
            Ok(text_ok(json!({
                "table": table_id,
                "count": records.len(),
                "records": records
            })))
        }

        "read_record" => {
            let table_id = args
                .get("table")
                .and_then(Value::as_str)
                .context("'table' is required")?;
            let id = safe_id(
                args.get("id")
                    .and_then(Value::as_str)
                    .context("'id' is required")?,
                "record id",
            )?;
            let schemas = check::extract_rich_tables(&manifest);
            let schema = schemas
                .iter()
                .find(|t| t.id == table_id)
                .with_context(|| format!("unknown data table '{table_id}'"))?;
            let dir = resolve_data_dir(&root, &manifest, &schema.dir)?;
            let file = ensure_within_base(&dir, &dir.join(format!("{id}.json")), "record file")?;
            if !file.is_file() {
                bail!(
                    "record '{id}' not found in table '{table_id}' ({})",
                    file.display()
                );
            }
            let val: Value = serde_json::from_str(&fs::read_to_string(&file)?)?;
            Ok(text_ok(val))
        }

        "write_record" => {
            let table_id = args
                .get("table")
                .and_then(Value::as_str)
                .context("'table' is required")?;
            let id = safe_id(
                args.get("id")
                    .and_then(Value::as_str)
                    .context("'id' is required")?,
                "record id",
            )?;
            let mut record = args
                .get("record")
                .cloned()
                .context("'record' object is required")?;
            let Some(obj) = record.as_object_mut() else {
                bail!("'record' must be a JSON object");
            };
            let schemas = check::extract_rich_tables(&manifest);
            let schema = schemas
                .iter()
                .find(|t| t.id == table_id)
                .with_context(|| format!("unknown data table '{table_id}'"))?;

            let value_id_str = |v: &Value| -> Option<String> {
                match v {
                    Value::String(s) => {
                        let trimmed = s.trim();
                        (!trimmed.is_empty()).then(|| trimmed.to_string())
                    }
                    Value::Number(n) => Some(n.to_string()),
                    _ => None,
                }
            };
            let id_field_type = schema
                .fields
                .iter()
                .find(|f| f.key == schema.id_field)
                .and_then(|f| f.field_type.as_deref());
            let id_field_is_integer =
                id_field_type.is_some_and(|ft| matches!(ft, "int" | "integer"));
            let id_field_is_numeric = id_field_is_integer
                || id_field_type.is_some_and(|ft| matches!(ft, "number" | "float"));

            match obj.get(&schema.id_field) {
                None => {
                    let inserted = if id_field_is_integer {
                        let parsed = id.parse::<i64>().with_context(|| {
                            format!(
                                "record id '{}' must be a valid integer for id field '{}'",
                                id, schema.id_field
                            )
                        })?;
                        Value::Number(parsed.into())
                    } else if id_field_is_numeric {
                        if let Ok(parsed_i) = id.parse::<i64>() {
                            Value::Number(parsed_i.into())
                        } else {
                            let parsed_f = id
                                .parse::<f64>()
                                .ok()
                                .filter(|f| f.is_finite())
                                .and_then(serde_json::Number::from_f64)
                                .with_context(|| {
                                    format!(
                                        "record id '{}' must be a valid finite number for id field '{}'",
                                        id, schema.id_field
                                    )
                                })?;
                            Value::Number(parsed_f)
                        }
                    } else {
                        Value::String(id.clone())
                    };
                    let Some(inserted_str) = value_id_str(&inserted) else {
                        bail!("record '{}' field could not be serialized", schema.id_field);
                    };
                    if inserted_str != id {
                        bail!(
                            "numeric record id '{}' must use canonical form '{}' (matching '{inserted_str}.json')",
                            id,
                            inserted_str
                        );
                    }
                    obj.insert(schema.id_field.clone(), inserted);
                }
                Some(Value::Null) => {
                    bail!("record is missing required id field '{}'", schema.id_field);
                }
                Some(existing_val) => {
                    let Some(rec_id_str) = value_id_str(existing_val) else {
                        bail!(
                            "record '{}' field must be a non-empty string or number",
                            schema.id_field
                        );
                    };
                    if rec_id_str != id {
                        bail!(
                            "record '{}' field ('{}') does not match target record id '{}' (written to '{id}.json')",
                            schema.id_field,
                            rec_id_str,
                            id
                        );
                    }
                }
            }
            let canonical_id_val = obj.get(&schema.id_field).cloned().unwrap_or(Value::Null);
            let canonical_id = value_id_str(&canonical_id_val).unwrap_or_else(|| id.clone());
            let canonical_num = id_field_is_numeric
                .then(|| canonical_id_val.as_f64())
                .flatten();

            let mut errs = Vec::new();
            let mut warns = Vec::new();
            check::validate_record_value(schema, &id, &record, &mut errs, &mut warns);
            if !errs.is_empty() {
                bail!("record validation failed:\n  {}", errs.join("\n  "));
            }

            let dir = resolve_data_dir(&root, &manifest, &schema.dir)?;
            let target_file_name = format!("{id}.json");
            let file = ensure_within_base(&dir, &dir.join(&target_file_name), "record file")?;
            if dir.is_dir() {
                for entry in fs::read_dir(&dir)?.flatten() {
                    let sib_path = entry.path();
                    if sib_path.extension().and_then(|e| e.to_str()) != Some("json") {
                        continue;
                    }
                    let Some(sib_name) = sib_path.file_name().and_then(|s| s.to_str()) else {
                        continue;
                    };
                    if sib_name.starts_with('.') || sib_name == target_file_name {
                        continue;
                    }
                    if ensure_within_base(&dir, &sib_path, "record file").is_err() {
                        continue;
                    }
                    if let Ok(sib_text) = fs::read_to_string(&sib_path) {
                        if let Ok(sib_json) = serde_json::from_str::<Value>(&sib_text) {
                            if let Some(sib_val) = sib_json.get(&schema.id_field) {
                                let same_str = value_id_str(sib_val)
                                    .is_some_and(|sib_id| sib_id == canonical_id);
                                let same_num = canonical_num
                                    .zip(sib_val.as_f64())
                                    .is_some_and(|(a, b)| a == b);
                                if same_str || same_num {
                                    bail!(
                                        "id '{}' is already used by '{}' in table '{}' — record ids must be unique within the table",
                                        canonical_id,
                                        sib_name,
                                        table_id
                                    );
                                }
                            }
                        }
                    }
                }
            }
            fs::create_dir_all(&dir)?;
            fs::write(&file, serde_json::to_string_pretty(&record)? + "\n")?;
            Ok(text_ok(json!({
                "ok": true,
                "table": table_id,
                "id": id,
                "path": file.strip_prefix(&root).unwrap_or(&file).display().to_string(),
                "warnings": warns
            })))
        }

        "list_scenes" => {
            let scenes = collect_project_scenes(&root, &manifest);
            Ok(text_ok(json!({
                "count": scenes.len(),
                "scenes": scenes
            })))
        }

        "read_scene" => {
            let wanted = args
                .get("path")
                .and_then(Value::as_str)
                .context("'path' is required")?;
            let file = resolve_existing_scene_path(&root, &manifest, wanted)?;
            let content = fs::read_to_string(&file)?;
            Ok(text_ok(json!({
                "path": file.strip_prefix(&root).unwrap_or(&file).display().to_string(),
                "content": content
            })))
        }

        "write_scene" => {
            let rel = args
                .get("path")
                .and_then(Value::as_str)
                .context("'path' is required")?;
            let content = args
                .get("content")
                .and_then(Value::as_str)
                .context("'content' is required")?;
            let target = resolve_writable_scene_path(&root, &manifest, rel)?;
            let rel_label = target
                .strip_prefix(&root)
                .unwrap_or(&target)
                .display()
                .to_string();

            let diags = check::check_scene_in_project(&root, &manifest, &target, content);
            if !diags.is_empty() {
                bail!(
                    ".scene compile check failed ({} error(s)):\n  {}",
                    diags.len(),
                    diags.join("\n  ")
                );
            }
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(&target, content)?;
            Ok(text_ok(json!({
                "ok": true,
                "path": rel_label,
                "compiled": true
            })))
        }

        "read_rules" => {
            let path = rules_path_for(&root, &manifest)?;
            let rel = path
                .strip_prefix(&root)
                .unwrap_or(&path)
                .display()
                .to_string();
            if !path.is_file() {
                return Ok(text_ok(json!({
                    "exists": false,
                    "path": rel,
                    "content": null
                })));
            }
            let content = fs::read_to_string(&path)?;
            let validation_errors = dotzuki_runner::validate_ruleset(&content);
            let parsed_summary = dotzuki_rules::Ruleset::from_ron(&content).ok().map(|rs| {
                json!({
                    "stats": rs.stats,
                    "types": rs.types,
                    "resources": rs.resources,
                    "type_chart": rs.type_chart.iter().map(|e| json!({
                        "atk": e.atk,
                        "def": e.def,
                        "mult": [e.mult.num, e.mult.den]
                    })).collect::<Vec<_>>(),
                    "effects": rs.effects.iter().map(|e| json!({
                        "id": e.id,
                        "kind": format!("{:?}", e.kind),
                        "power": e.power,
                        "type": e.mtype,
                        "accuracy": e.accuracy,
                        "hooks": e.hooks.len()
                    })).collect::<Vec<_>>()
                })
            });
            Ok(text_ok(json!({
                "exists": true,
                "path": rel,
                "valid": validation_errors.is_empty(),
                "diagnostics": validation_errors,
                "summary": parsed_summary,
                "content": content
            })))
        }

        "write_rules" => {
            let content = args
                .get("content")
                .and_then(Value::as_str)
                .context("'content' is required")?;
            let diags = dotzuki_runner::validate_ruleset(content);
            if !diags.is_empty() {
                bail!(
                    "rules.ron validation failed ({} error(s)):\n  {}",
                    diags.len(),
                    diags.join("\n  ")
                );
            }
            let path = rules_path_for(&root, &manifest)?;
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(&path, content)?;
            Ok(text_ok(json!({
                "ok": true,
                "path": path.strip_prefix(&root).unwrap_or(&path).display().to_string(),
                "valid": true
            })))
        }

        "inspect_map" => {
            let map_id = safe_id(
                args.get("map")
                    .and_then(Value::as_str)
                    .context("'map' is required")?,
                "map name",
            )?;
            let maps_dir = maps_dir_for(&root, &manifest)?;
            let map_dir = ensure_within_base(&maps_dir, &maps_dir.join(&map_id), "map directory")?;
            if !map_dir.is_dir() {
                bail!("map '{}' does not exist at {}", map_id, map_dir.display());
            }
            let report = build_map_inspection(&map_id, &map_dir)?;
            Ok(text_ok(report))
        }

        "write_map_objects" => {
            let map_id = safe_id(
                args.get("map")
                    .and_then(Value::as_str)
                    .context("'map' is required")?,
                "map name",
            )?;
            let objects_val = args
                .get("objects")
                .cloned()
                .context("'objects' JSON object is required")?;
            if !objects_val.is_object() {
                bail!("'objects' must be a JSON object");
            }
            // Validate deserialization against the runner's `MapObjects` schema.
            let parsed: dotzuki_runner::MapObjects = serde_json::from_value(objects_val.clone())
                .context("invalid objects.json structure")?;

            let maps_dir = maps_dir_for(&root, &manifest)?;
            let map_dir = ensure_within_base(&maps_dir, &maps_dir.join(&map_id), "map directory")?;
            if !map_dir.is_dir() {
                bail!("map '{}' does not exist at {}", map_id, map_dir.display());
            }

            // Bounds-check against `map.tmx.json` if present (enforcing physical
            // containment within `map_dir` so symlinked TMX files cannot escape).
            let mut warnings = Vec::new();
            let raw_tmx_path = map_dir.join("map.tmx.json");
            if fs::symlink_metadata(&raw_tmx_path).is_ok() {
                let tmx_path = ensure_within_base(&map_dir, &raw_tmx_path, "map.tmx.json")?;
                if tmx_path.is_file() {
                    if let Ok(tmx) = serde_json::from_str::<Value>(&fs::read_to_string(&tmx_path)?)
                    {
                        let w = tmx.get("width").and_then(Value::as_i64).unwrap_or(0) as i32;
                        let h = tmx.get("height").and_then(Value::as_i64).unwrap_or(0) as i32;
                        if w > 0 && h > 0 {
                            for npc in &parsed.npcs {
                                if npc.x < 0 || npc.y < 0 || npc.x >= w || npc.y >= h {
                                    warnings.push(format!(
                                        "NPC #{} at ({}, {}) is outside map bounds {}x{}",
                                        npc.id, npc.x, npc.y, w, h
                                    ));
                                }
                            }
                            for warp in &parsed.warps {
                                if warp.x < 0 || warp.y < 0 || warp.x >= w || warp.y >= h {
                                    warnings.push(format!(
                                        "warp at ({}, {}) is outside map bounds {}x{}",
                                        warp.x, warp.y, w, h
                                    ));
                                }
                            }
                        }
                    }
                }
            }

            let out_path =
                ensure_within_base(&map_dir, &map_dir.join(OBJECTS_SIDECAR), "objects.json")?;
            fs::write(
                &out_path,
                serde_json::to_string_pretty(&objects_val)? + "\n",
            )?;
            Ok(text_ok(json!({
                "ok": true,
                "map": map_id,
                "path": out_path.strip_prefix(&root).unwrap_or(&out_path).display().to_string(),
                "npcs": parsed.npcs.len(),
                "warps": parsed.warps.len(),
                "signs": parsed.signs.len(),
                "warnings": warnings
            })))
        }

        "simulate_battle" => {
            let encounter = args
                .get("encounter")
                .and_then(Value::as_str)
                .context("'encounter' is required")?
                .to_string();
            let runs = parse_bounded_u32_arg(args, "runs", 1, MAX_MCP_SIM_RUNS, 200)?;
            let max_turns = parse_bounded_u32_arg(args, "max_turns", 1, MAX_MCP_SIM_TURNS, 100)?;
            let total_turn_budget = u64::from(runs) * u64::from(max_turns);
            if total_turn_budget > MAX_MCP_SIM_TURN_BUDGET {
                bail!(
                    "requested simulation workload ({runs} runs * {max_turns} max_turns = {total_turn_budget}) exceeds MCP limit ({MAX_MCP_SIM_TURN_BUDGET})"
                );
            }
            let seed = match args.get("seed").filter(|v| !v.is_null()) {
                Some(v) => parse_u64_seed_json(v)?,
                None => DEFAULT_SIM_SEED,
            };
            let party_level = parse_optional_u8_range(args, "party_level", 1, 255)?;
            let party_override = args
                .get("party_override")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                });
            let skill_rotation = args
                .get("skill_rotation")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();

            let project = LoadedProject::load(&root)?;
            let report = simulate_battle(
                &project,
                &BattleSimOptions {
                    encounter_id: encounter,
                    runs,
                    max_turns,
                    seed,
                    party_override,
                    party_level,
                    member_levels: HashMap::new(),
                    skill_rotation,
                },
            )?;
            Ok(text_ok(serde_json::to_value(report)?))
        }

        "headless_playtest" => {
            let frames = parse_bounded_u32_arg(args, "frames", 1, MAX_MCP_PLAYTEST_FRAMES, 180)?;
            let steps = match args.get("steps").and_then(Value::as_str) {
                Some(s) if !s.trim().is_empty() => {
                    let parsed = parse_playtest_steps(s)?;
                    validate_playtest_step_budget(&parsed)?;
                    parsed
                }
                _ => vec![PlaytestStep::AutoAdvance {
                    frames,
                    cadence: 15,
                }],
            };
            let map = args
                .get("map")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let px = parse_optional_i32_range(args, "player_x", -4096, 4096)?;
            let py = parse_optional_i32_range(args, "player_y", -4096, 4096)?;
            let player_pos = match (px, py) {
                (Some(x), Some(y)) => Some((x, y)),
                (None, None) => None,
                _ => bail!("'player_x' and 'player_y' must be provided together"),
            };
            let mut initial_flags = HashMap::new();
            if let Some(obj) = args.get("flags").and_then(Value::as_object) {
                for (k, v) in obj {
                    if let Some(b) = v.as_bool() {
                        initial_flags.insert(k.clone(), b);
                    }
                }
            }
            let mut initial_vars = HashMap::new();
            if let Some(obj) = args.get("vars").and_then(Value::as_object) {
                for (k, v) in obj {
                    if let Some(n) = v.as_f64() {
                        initial_vars.insert(k.clone(), SaveVar::Number(n));
                    } else if let Some(s) = v.as_str() {
                        initial_vars.insert(k.clone(), SaveVar::Text(s.to_string()));
                    }
                }
            }
            let seed = match args.get("seed").filter(|v| !v.is_null()) {
                Some(v) => Some(parse_u64_seed_json(v)?),
                None => None,
            };
            let screenshot = match args
                .get("screenshot")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
            {
                Some(s) => {
                    let p = PathBuf::from(s);
                    let candidate = if p.is_absolute() { p } else { root.join(p) };
                    Some(ensure_within_base(&root, &candidate, "screenshot path")?)
                }
                None => None,
            };

            let project = LoadedProject::load(&root)?;
            let (report, png_bytes) = run_playtest_with_frame(
                project,
                &PlaytestOptions {
                    steps,
                    map,
                    player_pos,
                    lang: "en".to_string(),
                    initial_flags,
                    initial_vars,
                    seed,
                    screenshot,
                    step_screenshots_dir: None,
                    max_frames: Some(MAX_MCP_PLAYTEST_FRAMES),
                },
            )?;
            let png_b64 = base64::engine::general_purpose::STANDARD.encode(&png_bytes);
            let pretty = serde_json::to_string_pretty(&report)?;
            Ok(json!({
                "content": [
                    {
                        "type": "text",
                        "text": pretty
                    },
                    {
                        "type": "image",
                        "data": png_b64,
                        "mimeType": "image/png"
                    }
                ],
                "isError": false
            }))
        }

        other => bail!("unknown MCP tool '{other}'"),
    }
}

