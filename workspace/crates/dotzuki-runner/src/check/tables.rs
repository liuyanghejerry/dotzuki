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

