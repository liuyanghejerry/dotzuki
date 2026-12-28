// ── Scene & Map inspection helpers ──────────────────────────────────────────

fn collect_project_scenes(root: &Path, manifest: &Manifest) -> Vec<Value> {
    let mut raw_files: Vec<(String, String, String)> = Vec::new();
    let canon_root = fs::canonicalize(root).ok();
    let mut scene_entries: Vec<String> = Vec::new();
    let mut seen_rel = std::collections::HashSet::new();
    for rel in dotzuki_runner::project_query::discover_dsl_dirs(manifest) {
        let dir = root.join(rel);
        if !dir.is_dir() || ensure_within_base(root, &dir, "DSL dir").is_err() {
            continue;
        }
        for (ext, full_str) in discover_dsl_files(&dir) {
            if ensure_within_base(root, Path::new(&full_str), "DSL file").is_err() {
                continue;
            }
            let rel =
                check::to_project_rel_posix(root, canon_root.as_deref(), Path::new(&full_str));
            if !seen_rel.insert(rel.clone()) {
                continue;
            }
            let text = fs::read_to_string(&full_str).unwrap_or_default();
            if ext == "scene" {
                scene_entries.push(rel.clone());
            }
            raw_files.push((ext, rel, text));
        }
    }

    // Compile all project DSL files together using project-relative POSIX paths so
    // cross-file `@import "..."` scenes resolve with the exact same root boundary as
    // `LoadedProject` and `dotzuki check`.
    let mut ast_queue = Vec::new();
    let rep = compile_files_with_scene_asts(&raw_files, None, |scene| {
        ast_queue.push(scene);
    });
    let mut scenes_by_source: std::collections::HashMap<
        String,
        dotzuki_engine_dsl::ast::GameScene,
    > = std::collections::HashMap::new();
    let mut sorted_scene_files: Vec<&String> = raw_files
        .iter()
        .filter(|(ext, _, _)| ext == "scene")
        .map(|(_, path, _)| path)
        .collect();
    sorted_scene_files.sort();
    // `compile_files_with_scene_asts` sorts `files` by path and invokes
    // `on_scene` once per succeeded `.scene` file (those present in `rep.scenes`).
    let succeeded_sources: std::collections::HashSet<&str> =
        rep.scenes.iter().map(|(_, _, src)| src.as_str()).collect();
    let mut ast_iter = ast_queue.into_iter();
    for path in sorted_scene_files {
        if succeeded_sources.contains(path.as_str()) {
            if let Some(scene) = ast_iter.next() {
                scenes_by_source.insert(path.clone(), scene);
            }
        }
    }

    let mut seen = BTreeMap::new();
    for rel in scene_entries {
        if seen.contains_key(&rel) {
            continue;
        }
        let info = if let Some(scene) = scenes_by_source.get(&rel) {
            let storylines: Vec<Value> = scene
                .storylines
                .iter()
                .map(|sl| {
                    let triggers: Vec<Value> = sl
                        .triggers
                        .iter()
                        .map(|t| {
                            json!({
                                "map": t.map,
                                "npc": t.npc,
                                "on_enter": t.on_enter
                            })
                        })
                        .collect();
                    json!({
                        "name": sl.name,
                        "triggers": triggers
                    })
                })
                .collect();
            json!({
                "path": rel,
                "scene_name": scene.name,
                "storylines": storylines
            })
        } else {
            let file_diags: Vec<String> = rep
                .diagnostics
                .iter()
                .filter(|d| d.contains(&rel))
                .cloned()
                .collect();
            json!({
                "path": rel,
                "parse_error": true,
                "diagnostics": if file_diags.is_empty() { rep.diagnostics.clone() } else { file_diags }
            })
        };
        seen.insert(rel, info);
    }
    seen.into_values().collect()
}

/// Resolve `path` component-by-component, following both live and dangling
/// filesystem symlinks so containment checks reflect actual OS kernel path
/// resolution even before non-existent leaf directories/files are created.
fn resolve_real_path(path: &Path) -> Result<PathBuf> {
    resolve_real_path_bounded(path, 16)
}

fn resolve_real_path_bounded(path: &Path, hops_left: usize) -> Result<PathBuf> {
    use std::path::Component;
    if hops_left == 0 {
        bail!("too many symlink hops while resolving '{}'", path.display());
    }
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    };
    let comps: Vec<Component<'_>> = abs.components().collect();
    let mut acc = PathBuf::new();
    for (idx, comp) in comps.iter().enumerate() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                acc.pop();
            }
            Component::Prefix(_) | Component::RootDir => {
                acc.push(comp.as_os_str());
            }
            Component::Normal(seg) => {
                acc.push(seg);
                if let Ok(meta) = fs::symlink_metadata(&acc) {
                    if meta.file_type().is_symlink() {
                        if acc.exists() {
                            acc = fs::canonicalize(&acc)?;
                        } else {
                            let link_target = fs::read_link(&acc)?;
                            let parent = acc.parent().unwrap_or_else(|| Path::new("/"));
                            let mut redirected = if link_target.is_absolute() {
                                link_target
                            } else {
                                parent.join(link_target)
                            };
                            for rest in &comps[idx + 1..] {
                                redirected.push(rest.as_os_str());
                            }
                            return resolve_real_path_bounded(&redirected, hops_left - 1);
                        }
                    } else {
                        acc = fs::canonicalize(&acc)?;
                    }
                }
            }
        }
    }
    Ok(acc)
}

fn ensure_within_base(base: &Path, candidate: &Path, label: &str) -> Result<PathBuf> {
    let real_base = resolve_real_path(base)?;
    let real_cand = resolve_real_path(candidate)?;
    if real_cand == real_base || real_cand.starts_with(&real_base) {
        Ok(real_cand)
    } else {
        bail!(
            "access denied: {label} '{}' escapes project boundary '{}'",
            candidate.display(),
            real_base.display()
        )
    }
}

fn allowed_canonical_dsl_dirs(root: &Path, manifest: &Manifest) -> Result<Vec<PathBuf>> {
    let real_root = resolve_real_path(root)?;
    let mut dirs = Vec::new();
    for rel in dotzuki_runner::project_query::discover_dsl_dirs(manifest) {
        let dir = root.join(rel);
        if let Ok(real_dir) = resolve_real_path(&dir) {
            if real_dir == real_root || real_dir.starts_with(&real_root) {
                dirs.push(real_dir);
            }
        }
    }
    Ok(dirs)
}

fn resolve_existing_scene_path(root: &Path, manifest: &Manifest, query: &str) -> Result<PathBuf> {
    let q = query.trim().trim_start_matches("./");
    let allowed_dirs = allowed_canonical_dsl_dirs(root, manifest)?;
    if let Ok(direct) = ensure_within_base(root, &root.join(q), "scene path") {
        if direct.is_file()
            && allowed_dirs
                .iter()
                .any(|d| direct == *d || direct.starts_with(d))
        {
            return Ok(direct);
        }
    }
    for dir in &allowed_dirs {
        for (ext, full_str) in discover_dsl_files(dir) {
            if ext != "scene" {
                continue;
            }
            let Ok(full) = ensure_within_base(dir, Path::new(&full_str), "scene path") else {
                continue;
            };
            let stem = full
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            let parent_name = full
                .parent()
                .and_then(|p| p.file_name())
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            let full_norm = full.to_string_lossy();
            if stem == q
                || (stem == "script" && parent_name == q)
                || full_norm.ends_with(&format!("/{q}"))
                || full_norm.ends_with(&format!("/{q}.scene"))
            {
                return Ok(full);
            }
        }
    }
    bail!("scene '{}' not found", query)
}

fn resolve_writable_scene_path(root: &Path, manifest: &Manifest, rel: &str) -> Result<PathBuf> {
    let clean = rel.trim().trim_start_matches("./");
    if !clean.ends_with(".scene") || Path::new(clean).is_absolute() {
        bail!(
            "scene path '{}' must be a project-relative '.scene' file",
            rel
        );
    }
    let real_target = ensure_within_base(root, &root.join(clean), "scene path")?;
    let allowed_dirs = allowed_canonical_dsl_dirs(root, manifest)?;
    if !allowed_dirs
        .iter()
        .any(|d| real_target == *d || real_target.starts_with(d))
    {
        let real_root = resolve_real_path(root)?;
        let allowed_labels: Vec<String> = allowed_dirs
            .iter()
            .map(|d| {
                d.strip_prefix(&real_root)
                    .unwrap_or(d)
                    .display()
                    .to_string()
            })
            .collect();
        bail!(
            "scene path '{}' must reside inside one of the project's DSL directories: {:?}",
            rel,
            allowed_labels
        );
    }
    Ok(real_target)
}

/// Maximum tile cells permitted when inspecting a TMX map (`1024 × 1024`).
const MAX_INSPECT_MAP_CELLS: usize = 1_048_576;

/// Build an LLM-friendly map inspection payload including an ASCII collision
/// and entity overlay grid.
pub fn build_map_inspection(map_id: &str, map_dir: &Path) -> Result<Value> {
    let canon_map_dir = ensure_within_base(map_dir, map_dir, "map directory")?;
    let mut sidecar_path: Option<PathBuf> = None;
    for name in [OBJECTS_SIDECAR, LEGACY_SIDECAR] {
        let candidate = canon_map_dir.join(name);
        if fs::symlink_metadata(&candidate).is_ok() {
            let safe = ensure_within_base(&canon_map_dir, &candidate, "map objects sidecar")?;
            if safe.is_file() {
                sidecar_path = Some(safe);
                break;
            }
        }
    }
    let (objects_raw, objects): (Value, dotzuki_runner::MapObjects) = match &sidecar_path {
        Some(p) => {
            let raw: Value = serde_json::from_str(&fs::read_to_string(p)?)
                .with_context(|| format!("failed to parse {}", p.display()))?;
            let typed: dotzuki_runner::MapObjects = serde_json::from_value(raw.clone())
                .with_context(|| format!("invalid map objects schema in {}", p.display()))?;
            (raw, typed)
        }
        None => (
            json!({ "npcs": [], "warps": [], "signs": [] }),
            dotzuki_runner::MapObjects::default(),
        ),
    };

    let raw_tmx_path = canon_map_dir.join("map.tmx.json");
    let tmx_path = if fs::symlink_metadata(&raw_tmx_path).is_ok() {
        let safe = ensure_within_base(&canon_map_dir, &raw_tmx_path, "map.tmx.json")?;
        safe.is_file().then_some(safe)
    } else {
        None
    };
    let Some(tmx_path) = tmx_path else {
        let raw_backdrop = canon_map_dir.join("source.png");
        let has_backdrop = if fs::symlink_metadata(&raw_backdrop).is_ok() {
            ensure_within_base(&canon_map_dir, &raw_backdrop, "map backdrop")?.is_file()
        } else {
            false
        };
        return Ok(json!({
            "map": map_id,
            "has_tmx": false,
            "has_backdrop": has_backdrop,
            "objects": objects_raw,
        }));
    };

    let tmx: Value = serde_json::from_str(&fs::read_to_string(&tmx_path)?)
        .with_context(|| format!("failed to parse {}", tmx_path.display()))?;
    let raw_w = tmx.get("width").and_then(Value::as_u64).unwrap_or(0);
    let raw_h = tmx.get("height").and_then(Value::as_u64).unwrap_or(0);
    let width = usize::try_from(raw_w).unwrap_or(usize::MAX);
    let height = usize::try_from(raw_h).unwrap_or(usize::MAX);
    let Some(cells) = (width > 0 && height > 0)
        .then(|| width.checked_mul(height))
        .flatten()
        .filter(|&c| c <= MAX_INSPECT_MAP_CELLS)
    else {
        bail!(
            "invalid or oversized map dimensions {}x{} in {} (max {} cells)",
            raw_w,
            raw_h,
            tmx_path.display(),
            MAX_INSPECT_MAP_CELLS
        );
    };
    let tile_w = tmx.get("tilewidth").and_then(Value::as_u64).unwrap_or(16);
    let tile_h = tmx.get("tileheight").and_then(Value::as_u64).unwrap_or(16);

    // Allocate ONLY the bounded 96×96 preview window while streaming layer counts
    // so large maps never allocate full-map grid vectors.
    let max_vis_w = width.min(96);
    let max_vis_h = height.min(96);
    let vis_cells = max_vis_w * max_vis_h;
    let mut vis_collision = vec![false; vis_cells];
    let mut vis_stairs = vec![0u64; vis_cells];
    let mut vis_ground = vec![0u64; vis_cells];
    let mut ground_assigned = false;
    let mut blocked_cells = 0usize;
    let mut layer_summaries = Vec::new();

    if let Some(layers) = tmx.get("layers").and_then(Value::as_array) {
        for layer in layers {
            let lname = layer.get("name").and_then(Value::as_str).unwrap_or("");
            let empty = Vec::new();
            let data = layer
                .get("data")
                .and_then(Value::as_array)
                .unwrap_or(&empty);
            let non_zero = data.iter().filter(|v| v.as_u64().unwrap_or(0) != 0).count();
            layer_summaries.push(json!({
                "name": lname,
                "non_empty_cells": non_zero,
                "total_cells": data.len()
            }));
            if lname == "collision" {
                blocked_cells = data
                    .iter()
                    .take(cells)
                    .filter(|v| v.as_u64().unwrap_or(0) != 0)
                    .count();
                for y in 0..max_vis_h {
                    let row_base = y * width;
                    for x in 0..max_vis_w {
                        if let Some(v) = data.get(row_base + x) {
                            vis_collision[y * max_vis_w + x] = v.as_u64().unwrap_or(0) != 0;
                        }
                    }
                }
            } else if lname == "stairs" {
                for y in 0..max_vis_h {
                    let row_base = y * width;
                    for x in 0..max_vis_w {
                        if let Some(v) = data.get(row_base + x) {
                            vis_stairs[y * max_vis_w + x] = v.as_u64().unwrap_or(0) & 0x1FFF_FFFF;
                        }
                    }
                }
            } else if lname == "ground" || !ground_assigned {
                if lname == "ground" || non_zero > 0 {
                    ground_assigned = true;
                }
                for y in 0..max_vis_h {
                    let row_base = y * width;
                    for x in 0..max_vis_w {
                        if let Some(v) = data.get(row_base + x) {
                            vis_ground[y * max_vis_w + x] = v.as_u64().unwrap_or(0) & 0x1FFF_FFFF;
                        }
                    }
                }
            }
        }
    }

    let mut ascii_rows = Vec::with_capacity(max_vis_h);
    for y in 0..max_vis_h {
        let mut row = String::with_capacity(max_vis_w);
        for x in 0..max_vis_w {
            let (ix, iy) = (x as i32, y as i32);
            let idx = y * max_vis_w + x;
            let ch = if objects.npcs.iter().any(|n| n.x == ix && n.y == iy) {
                'N'
            } else if objects.warps.iter().any(|w| w.x == ix && w.y == iy) {
                'W'
            } else if objects.signs.iter().any(|s| s.x == ix && s.y == iy) {
                'S'
            } else if vis_stairs[idx] == 1 {
                '^'
            } else if vis_stairs[idx] == 2 {
                'v'
            } else if vis_collision[idx] {
                '#'
            } else if objects
                .encounters
                .as_ref()
                .is_some_and(|e| e.zones.iter().any(|z| z.contains(ix, iy)))
            {
                'E'
            } else if vis_ground[idx] == 0 {
                ' '
            } else {
                '.'
            };
            row.push(ch);
        }
        ascii_rows.push(format!("{y:02} | {row}"));
    }

    let walkable_count = cells.saturating_sub(blocked_cells);

    Ok(json!({
        "map": map_id,
        "has_tmx": true,
        "width": width,
        "height": height,
        "tile_width": tile_w,
        "tile_height": tile_h,
        "walkable_cells": walkable_count,
        "blocked_cells": blocked_cells,
        "layers": layer_summaries,
        "legend": "'.'=walkable, '#'=blocked(collision), ' '=empty(gid 0), 'N'=NPC, 'W'=Warp, 'S'=Sign, 'E'=EncounterZone, '^'=StairUp, 'v'=StairDown",
        "ascii_grid": ascii_rows.join("\n"),
        "truncated": width > max_vis_w || height > max_vis_h,
        "objects": objects_raw,
    }))
}

