// ── Map integrity checks (warps, bounds, collision, encounters, sprites) ────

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

fn maps_dir_rel(manifest: &Manifest) -> String {
    let maps_sub = manifest
        .activities
        .iter()
        .find(|a| a.kind == "map")
        .and_then(|a| a.config.get("mapsDir"))
        .and_then(|v| v.as_str())
        .unwrap_or(DEFAULT_MAPS_DIR);
    join_path(&manifest.data_root, maps_sub)
}

fn gfx_dir_rel(manifest: &Manifest) -> String {
    let gfx = manifest.gfx_root.as_deref().unwrap_or("gfx");
    join_path("", gfx)
}

fn discover_map_ids(files: &dyn ProjectFiles, maps_rel: &str) -> BTreeSet<String> {
    let mut ids = BTreeSet::new();
    for path in files.list(maps_rel) {
        let rest = if maps_rel.is_empty() {
            Some(path.as_str())
        } else {
            path.strip_prefix(maps_rel)
                .and_then(|s| s.strip_prefix('/'))
        };
        let Some(rest) = rest else { continue };
        if let Some((map_id, _tail)) = rest.split_once('/') {
            if !map_id.is_empty() {
                ids.insert(map_id.to_string());
            }
        }
    }
    ids
}

fn validate_maps(
    manifest: &Manifest,
    files: &dyn ProjectFiles,
    tables: &LoadedTableIndex,
    strict: bool,
    diags: &mut Vec<String>,
    _warnings: &mut Vec<String>,
) -> BTreeMap<String, ParsedMapSummary> {
    let mut maps = BTreeMap::new();
    let maps_rel = maps_dir_rel(manifest);
    let maps_disp = vfs_display_path(files, &maps_rel);
    let entry_map = manifest.game.as_ref().and_then(|g| g.entry_map.as_deref());
    if !vfs_dir_exists(files, &maps_rel) {
        if let Some(entry) = entry_map {
            diags.push(format!(
                "game.entryMap '{}' does not match any map with map.tmx.json under {}",
                entry,
                maps_disp.display()
            ));
        }
        return maps;
    }

    for map_id in discover_map_ids(files, &maps_rel) {
        let map_dir_rel = join_path(&maps_rel, &map_id);
        let tmx_rel = join_path(&map_dir_rel, "map.tmx.json");
        if !files.exists(&tmx_rel) {
            continue;
        }
        let tmx_disp = vfs_display_path(files, &tmx_rel);
        let tmx_bytes = match files.read_bytes(&tmx_rel) {
            Ok(b) => b,
            Err(e) => {
                diags.push(format!(
                    "map '{}': failed to read {}: {e}",
                    map_id,
                    tmx_disp.display()
                ));
                continue;
            }
        };
        let tmx_text = match std::str::from_utf8(&tmx_bytes) {
            Ok(t) => t,
            Err(e) => {
                diags.push(format!(
                    "map '{}': failed to read {}: {e}",
                    map_id,
                    tmx_disp.display()
                ));
                continue;
            }
        };
        let tmx = match parse_tmx(tmx_text) {
            Ok(t) => t,
            Err(e) => {
                diags.push(format!(
                    "map '{}': invalid TMX schema in {}: {e}",
                    map_id,
                    tmx_disp.display()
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
                tmx_disp.display(),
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
                tmx_disp.display(),
                tile_w,
                tile_h
            ));
        } else if tile_w != tile_h {
            diags.push(format!(
                "map '{}' ({}): non-square tile dimensions ({}x{}); runtime renderer requires tilewidth == tileheight",
                map_id,
                tmx_disp.display(),
                tile_w,
                tile_h
            ));
        }

        let tileset_rel = join_path(&map_dir_rel, "tileset.png");
        let tileset_disp = vfs_display_path(files, &tileset_rel);
        if !files.exists(&tileset_rel) {
            diags.push(format!(
                "map '{}': missing required tileset {}",
                map_id,
                tileset_disp.display()
            ));
        } else if tile_w > 0 && tile_h > 0 {
            match files.read_bytes(&tileset_rel) {
                Ok(png_bytes) => {
                    if let Err(e) = PngTileset::from_png_bytes(&png_bytes, tile_w, tile_h) {
                        diags.push(format!(
                            "map '{}' ({}): invalid tileset.png: {e:#}",
                            map_id,
                            tileset_disp.display()
                        ));
                    }
                }
                Err(e) => {
                    diags.push(format!(
                        "map '{}' ({}): failed to read tileset.png: {e}",
                        map_id,
                        tileset_disp.display()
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

        let sidecar_rel = [OBJECTS_SIDECAR, LEGACY_SIDECAR]
            .into_iter()
            .map(|name| join_path(&map_dir_rel, name))
            .find(|rel| files.exists(rel));
        let mut sidecar_disp = None;
        let objects = if let Some(ref sp_rel) = sidecar_rel {
            let disp = vfs_display_path(files, sp_rel);
            let parsed = files.read_bytes(sp_rel).and_then(|b| {
                let t = std::str::from_utf8(&b)?;
                Ok(serde_json::from_str::<MapObjects>(t)?)
            });
            sidecar_disp = Some(disp.clone());
            match parsed {
                Ok(obj) => obj,
                Err(e) => {
                    diags.push(format!(
                        "map '{}': failed to parse {}: {e}",
                        map_id,
                        disp.display()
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
                objects_path: sidecar_disp,
            },
        );
    }

    if let Some(entry_map) = entry_map {
        if !maps.contains_key(entry_map) {
            diags.push(format!(
                "game.entryMap '{}' does not match any map with map.tmx.json under {}",
                entry_map,
                maps_disp.display()
            ));
        }
    }

    let gfx_rel_root = gfx_dir_rel(manifest);
    let gfx_disp = vfs_display_path(files, &gfx_rel_root);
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
                let candidates = walk_sheet_candidates(gfx_rel, sprite);
                let found =
                    !candidates.is_empty() && candidates.iter().any(|rel| files.exists(rel));
                if !found {
                    let expected = candidates
                        .first()
                        .map(|c| vfs_display_path(files, c))
                        .unwrap_or_else(|| gfx_disp.join(sprite));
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

