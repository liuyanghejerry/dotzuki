// ── Scripted Headless Playtest & State Oracle ───────────────────────────────

/// A single high-level input step for [`run_playtest`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PlaytestStep {
    /// Advance `frames` idle frames with no buttons held.
    Frames { frames: u32 },
    /// Tap `mask` for 1 frame followed by `settle_frames` idle frames (default 1)
    /// so consecutive `press:A` steps register distinct `just_pressed` edges.
    Press { mask: u16, settle_frames: u32 },
    /// Hold `mask` continuously for `frames` frames.
    Hold { mask: u16, frames: u32 },
    /// Step `tiles` tiles in `mask` direction, counting actual actor tile steps
    /// (adapting automatically to 16px, 24px, or 32px map tile sizes and walk/run speed).
    Move { mask: u16, tiles: u32 },
    /// Advance `frames` frames, tapping `A` every `cadence` frames (default 15)
    /// to page through dialogue/choices automatically.
    AutoAdvance { frames: u32, cadence: u32 },
}

/// Parse a `+`-joined button chord (`"A"`, `"Right"`, `"Down+B"`, `"Start"`).
pub fn parse_button_chord(spec: &str) -> Result<u16> {
    let mut mask = 0u16;
    for part in spec.split('+') {
        let btn = match part.trim().to_ascii_lowercase().as_str() {
            "a" => GbButton::A,
            "b" => GbButton::B,
            "start" => GbButton::Start,
            "select" => GbButton::Select,
            "up" | "u" => GbButton::Up,
            "down" | "d" => GbButton::Down,
            "left" | "l" => GbButton::Left,
            "right" | "r" => GbButton::Right,
            other => bail!(
                "unknown button '{other}' (expected A, B, Start, Select, Up, Down, Left, Right)"
            ),
        };
        mask |= btn.bit_mask();
    }
    if mask == 0 {
        bail!("empty button specification");
    }
    Ok(mask)
}

/// Parse a concise step DSL string into [`PlaytestStep`]s.
///
/// Supported step tokens (separated by `,`, `;`, or newlines):
/// - `frames:60` / `wait:60`
/// - `press:A` / `tap:A` / `press:A:4`
/// - `hold:Right:16` / `hold:Down+B:32`
/// - `move:Right:3` (holds direction for `3 * 16` frames)
/// - `auto_advance:120` / `auto:120` / `auto_advance:120:20`
pub fn parse_playtest_steps(spec: &str) -> Result<Vec<PlaytestStep>> {
    let mut out = Vec::new();
    for raw in spec.split([',', ';', '\n']) {
        let token = raw.trim();
        if token.is_empty() {
            continue;
        }
        let parts: Vec<&str> = token.split(':').map(str::trim).collect();
        match parts[0].to_ascii_lowercase().as_str() {
            "frames" | "wait" => {
                if parts.len() != 2 {
                    bail!("expected 'frames:<N>', got '{token}'");
                }
                let frames: u32 = parts[1]
                    .parse()
                    .with_context(|| format!("invalid frame count in '{token}'"))?;
                out.push(PlaytestStep::Frames { frames });
            }
            "press" | "tap" => {
                if parts.len() < 2 || parts.len() > 3 {
                    bail!("expected 'press:<Button>[:<settle_frames>]', got '{token}'");
                }
                let mask = parse_button_chord(parts[1])?;
                let settle_frames = if parts.len() == 3 {
                    parts[2]
                        .parse()
                        .with_context(|| format!("invalid settle frames in '{token}'"))?
                } else {
                    1
                };
                out.push(PlaytestStep::Press {
                    mask,
                    settle_frames,
                });
            }
            "hold" => {
                if parts.len() != 3 {
                    bail!("expected 'hold:<Button>:<frames>', got '{token}'");
                }
                let mask = parse_button_chord(parts[1])?;
                let frames: u32 = parts[2]
                    .parse()
                    .with_context(|| format!("invalid frame count in '{token}'"))?;
                out.push(PlaytestStep::Hold { mask, frames });
            }
            "move" | "walk" => {
                if parts.len() != 3 {
                    bail!("expected 'move:<Direction>:<tiles>', got '{token}'");
                }
                let mask = parse_button_chord(parts[1])?;
                let tiles: u32 = parts[2]
                    .parse()
                    .with_context(|| format!("invalid tile count in '{token}'"))?;
                out.push(PlaytestStep::Move { mask, tiles });
            }
            "auto_advance" | "auto" => {
                if parts.len() < 2 || parts.len() > 3 {
                    bail!("expected 'auto_advance:<frames>[:<cadence>]', got '{token}'");
                }
                let frames: u32 = parts[1]
                    .parse()
                    .with_context(|| format!("invalid frame count in '{token}'"))?;
                let cadence = if parts.len() == 3 {
                    parts[2]
                        .parse()
                        .with_context(|| format!("invalid cadence in '{token}'"))?
                } else {
                    15
                };
                out.push(PlaytestStep::AutoAdvance { frames, cadence });
            }
            _ => bail!(
                "unknown playtest step '{token}' (expected frames:N, press:BTN, hold:BTN:N, move:DIR:TILES, or auto_advance:N)"
            ),
        }
    }
    Ok(out)
}

/// Framebuffer pixel statistics used to detect blank-screen or stuck-fade bugs.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PixelStats {
    pub width: u32,
    pub height: u32,
    pub non_black_pixels: u32,
    pub total_pixels: u32,
    pub non_black_pixel_ratio: f64,
    pub distinct_colors_sampled: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blank_screen_warning: Option<String>,
}

/// Compute [`PixelStats`] over a rendered [`FrameBuffer`].
pub fn analyze_framebuffer(fb: &FrameBuffer) -> PixelStats {
    let total_pixels = fb.width() * fb.height();
    let mut non_black_pixels = 0u32;
    let mut sampled_colors = std::collections::HashSet::new();
    for (idx, px) in fb.data.chunks_exact(4).enumerate() {
        if px[0] > 4 || px[1] > 4 || px[2] > 4 {
            non_black_pixels += 1;
        }
        if idx % 13 == 0 {
            sampled_colors.insert([px[0] >> 2, px[1] >> 2, px[2] >> 2]);
        }
    }
    let non_black_pixel_ratio = if total_pixels == 0 {
        0.0
    } else {
        non_black_pixels as f64 / total_pixels as f64
    };
    let blank_screen_warning = if non_black_pixel_ratio < 0.01 {
        Some(
            "Rendered frame is >99% black — possible blank-screen bug, missing tileset, or mid-fade blackout"
                .to_string(),
        )
    } else {
        None
    };
    PixelStats {
        width: fb.width(),
        height: fb.height(),
        non_black_pixels,
        total_pixels,
        non_black_pixel_ratio,
        distinct_colors_sampled: sampled_colors.len(),
        blank_screen_warning,
    }
}

/// Encode a [`FrameBuffer`] as an 8-bit RGBA PNG in memory.
pub fn encode_png_bytes(fb: &FrameBuffer) -> Result<Vec<u8>> {
    let mut buf = std::io::Cursor::new(Vec::new());
    image::write_buffer_with_format(
        &mut buf,
        &fb.data,
        fb.width(),
        fb.height(),
        image::ColorType::Rgba8,
        image::ImageFormat::Png,
    )
    .context("failed to encode framebuffer PNG")?;
    Ok(buf.into_inner())
}

/// Options for [`run_playtest`].
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PlaytestOptions {
    /// Sequence of high-level playtest steps (defaults to `auto_advance:180` when empty).
    #[serde(default)]
    pub steps: Vec<PlaytestStep>,
    /// Optional map override (`None` boots `game.entryMap`).
    #[serde(default)]
    pub map: Option<String>,
    /// Optional starting player tile `(x, y)` override (places player in overworld).
    #[serde(default)]
    pub player_pos: Option<(i32, i32)>,
    /// UI/script language (`"en"` or `"zh"`, default `"en"`).
    #[serde(default)]
    pub lang: String,
    /// Persistent flags seeded prior to boot.
    #[serde(default)]
    pub initial_flags: HashMap<String, bool>,
    /// Persistent cross-scene variables seeded prior to boot.
    #[serde(default)]
    pub initial_vars: HashMap<String, SaveVar>,
    /// Optional deterministic RNG seed for encounters/battles during the playtest.
    #[serde(default)]
    pub seed: Option<u64>,
    /// Optional PNG output path for the final frame.
    #[serde(default)]
    pub screenshot: Option<PathBuf>,
    /// Optional directory for intermediate per-step screenshots (`step_00.png`, …).
    #[serde(default)]
    pub step_screenshots_dir: Option<PathBuf>,
    /// Optional hard cap on cumulative executed frames across all steps
    /// (including movement interpolation and map-warp settling).
    #[serde(default)]
    pub max_frames: Option<u32>,
}

/// Lower bound on the number of frames a sequence of [`PlaytestStep`]s is
/// guaranteed to execute on any map (used to fail obviously oversized scripts
/// before booting [`RunnerGame`], while [`PlaytestOptions::max_frames`] enforces
/// the exact cumulative budget during live movement and warp settling).
pub fn min_playtest_step_frames(steps: &[PlaytestStep]) -> u64 {
    let mut total = 0u64;
    for step in steps {
        let cost = match *step {
            PlaytestStep::Frames { frames } => u64::from(frames),
            PlaytestStep::Press { settle_frames, .. } => {
                1u64.saturating_add(u64::from(settle_frames))
            }
            PlaytestStep::Hold { frames, .. } => u64::from(frames),
            PlaytestStep::Move { tiles, .. } => u64::from(tiles),
            PlaytestStep::AutoAdvance { frames, .. } => u64::from(frames),
        };
        total = total.saturating_add(cost);
    }
    total
}

/// Enriched party member state in [`PlaytestSnapshot`].
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PartyMemberSnapshot {
    pub id: String,
    pub name: String,
    pub hp: u32,
    pub max_hp: u32,
    pub mp: u32,
    pub max_mp: u32,
    pub level: u8,
    pub exp: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub equipment: HashMap<String, String>,
}

/// Complete game state snapshot captured at the end of [`run_playtest`].
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlaytestSnapshot {
    pub map: Option<String>,
    pub player: PlayerSave,
    pub money: u32,
    pub flags: BTreeMap<String, bool>,
    pub vars: BTreeMap<String, SaveVar>,
    pub party: Vec<PartyMemberSnapshot>,
    pub bag: BTreeMap<String, u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_dialogue: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub choice_options: Option<Vec<String>>,
    pub in_battle: bool,
    pub whiteout_active: bool,
}

/// Structured result returned by [`run_playtest`].
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlaytestReport {
    pub frames_executed: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub screenshot_path: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub step_screenshots: Vec<String>,
    pub pixel_stats: PixelStats,
    pub save_snapshot: PlaytestSnapshot,
}

#[cfg(not(target_arch = "wasm32"))]
struct TempSaveGuard(PathBuf);

#[cfg(not(target_arch = "wasm32"))]
impl TempSaveGuard {
    fn new() -> Self {
        use std::sync::atomic::{AtomicU32, Ordering};
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let path = std::env::temp_dir().join(format!(
            "dotzuki-playtest-save-{}-{n}.json",
            std::process::id()
        ));
        for slot in 0..crate::save::SAVE_SLOTS {
            let _ = std::fs::remove_file(crate::save::slot_path(&path, slot));
        }
        Self(path)
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for TempSaveGuard {
    fn drop(&mut self) {
        for slot in 0..crate::save::SAVE_SLOTS {
            let _ = std::fs::remove_file(crate::save::slot_path(&self.0, slot));
        }
    }
}

/// Drive [`RunnerGame`] through `opts.steps`, returning both the structured
/// [`PlaytestReport`] and the raw PNG bytes of the final rendered frame.
#[cfg(not(target_arch = "wasm32"))]
pub fn run_playtest_with_frame(
    project: LoadedProject,
    opts: &PlaytestOptions,
) -> Result<(PlaytestReport, Vec<u8>)> {
    let steps = if opts.steps.is_empty() {
        vec![PlaytestStep::AutoAdvance {
            frames: 180,
            cadence: 15,
        }]
    } else {
        opts.steps.clone()
    };
    if let Some(limit) = opts.max_frames {
        let min_frames = min_playtest_step_frames(&steps);
        if min_frames > u64::from(limit) {
            anyhow::bail!(
                "playtest step workload (at least {min_frames} frames) exceeds maximum frame budget ({limit} frames)"
            );
        }
    }

    let tmp_save = TempSaveGuard::new();
    let has_seed_state = !opts.initial_flags.is_empty()
        || !opts.initial_vars.is_empty()
        || opts.player_pos.is_some();
    let seed = has_seed_state.then(|| RunnerSeed {
        flags: opts.initial_flags.clone(),
        vars: opts.initial_vars.clone(),
        player_pos: opts.player_pos,
        completed_storylines: Default::default(),
    });

    let default_bag: BTreeMap<String, u32> = project
        .manifest()
        .battle
        .as_ref()
        .and_then(|b| b.items.as_ref())
        .map(|i| i.starting.iter().map(|(k, v)| (k.clone(), *v)).collect())
        .unwrap_or_default();

    let mut game = RunnerGame::new_with_seed(
        project,
        RunnerOptions {
            map: opts.map.clone(),
            lang: if opts.lang.is_empty() {
                "en".to_string()
            } else {
                opts.lang.clone()
            },
            watch: false,
            headless: true,
            pcm_audio: false,
            fresh: true,
            save_file: Some(tmp_save.0.clone()),
            rng_script: None,
            rng_seed: opts.seed,
            write_saves: false,
            external_saves: false,
        },
        seed,
    )?;

    let mut input = InputState::new();
    let mut frames_executed = 0u32;
    let mut step_screenshots = Vec::new();
    let max_frames = opts.max_frames;

    let tick_frame = |game: &mut RunnerGame,
                      input: &mut InputState,
                      mask: u16,
                      frames_executed: &mut u32|
     -> Result<()> {
        if let Some(limit) = max_frames {
            if *frames_executed >= limit {
                anyhow::bail!("playtest exceeded maximum frame budget ({limit} frames)");
            }
        }
        input.set_from_bitmask(mask);
        game.update(input);
        input.begin_frame();
        *frames_executed = frames_executed.saturating_add(1);
        Ok(())
    };

    for (step_idx, step) in steps.iter().enumerate() {
        match *step {
            PlaytestStep::Frames { frames } => {
                for _ in 0..frames {
                    tick_frame(&mut game, &mut input, 0, &mut frames_executed)?;
                }
            }
            PlaytestStep::Press {
                mask,
                settle_frames,
            } => {
                tick_frame(&mut game, &mut input, mask, &mut frames_executed)?;
                for _ in 0..settle_frames {
                    tick_frame(&mut game, &mut input, 0, &mut frames_executed)?;
                }
                // Release buttons cleanly in logical input state even when
                // `settle_frames == 0`, so consecutive `press:A:0, press:A:0`
                // steps always generate distinct `just_pressed` edges.
                input.set_from_bitmask(0);
                input.begin_frame();
            }
            PlaytestStep::Hold { mask, frames } => {
                for _ in 0..frames {
                    tick_frame(&mut game, &mut input, mask, &mut frames_executed)?;
                }
                // Release buttons cleanly at end of hold so a subsequent Press sees an edge.
                input.set_from_bitmask(0);
                input.begin_frame();
            }
            PlaytestStep::Move { mask, tiles } => {
                let settle_movement = |game: &mut RunnerGame,
                                       input: &mut InputState,
                                       frames_executed: &mut u32|
                 -> Result<()> {
                    let mut budget = game.move_settle_budget_frames();
                    let mut guard = 0u32;
                    while game.is_player_moving() {
                        // A warp transition may load a destination map with larger
                        // tile dimensions mid-fade; expand the budget dynamically.
                        budget = budget.max(game.move_settle_budget_frames());
                        if guard >= budget {
                            anyhow::bail!(
                                "playtest Move step did not finish settling movement/warp within {budget} frames"
                            );
                        }
                        tick_frame(game, input, 0, frames_executed)?;
                        guard += 1;
                    }
                    Ok(())
                };

                for _ in 0..tiles {
                    // Settle any already-interpolating step (e.g. from a preceding
                    // `hold:Right:1`) before counting or initiating a new `Move` tile.
                    settle_movement(&mut game, &mut input, &mut frames_executed)?;
                    let prev_tile = game.player_tile();
                    let prev_map = game.current_map_id().map(str::to_string);
                    let attempt_frames = game.current_tile_walk_frames();

                    tick_frame(&mut game, &mut input, mask, &mut frames_executed)?;

                    if game.is_player_moving()
                        || game.player_tile() != prev_tile
                        || game.current_map_id().map(str::to_string) != prev_map
                    {
                        // Release directional input immediately once the 1-tile step
                        // initiates so interpolation (and any triggered warp transition)
                        // finishes cleanly without starting an extra step.
                        settle_movement(&mut game, &mut input, &mut frames_executed)?;
                    } else {
                        for _ in 1..attempt_frames {
                            tick_frame(&mut game, &mut input, mask, &mut frames_executed)?;
                            if game.is_player_moving() || game.player_tile() != prev_tile {
                                settle_movement(&mut game, &mut input, &mut frames_executed)?;
                                break;
                            }
                        }
                    }
                }
                input.set_from_bitmask(0);
                input.begin_frame();
            }
            PlaytestStep::AutoAdvance { frames, cadence } => {
                for f in 0..frames {
                    let mask = if cadence > 0 && f % cadence == 0 {
                        GbButton::A.bit_mask()
                    } else {
                        0
                    };
                    tick_frame(&mut game, &mut input, mask, &mut frames_executed)?;
                    // When `cadence == 1` (`auto_advance:N:1`), reset the
                    // logical previous-frame button state between frames so
                    // every frame registers a distinct `just_pressed(A)` edge.
                    if mask != 0 && cadence == 1 {
                        input.set_from_bitmask(0);
                        input.begin_frame();
                    }
                }
                input.set_from_bitmask(0);
                input.begin_frame();
            }
        }

        if let Some(dir) = &opts.step_screenshots_dir {
            let (sw, sh) = game.screen_size();
            let mut step_fb = FrameBuffer::new(RenderConfig::new(sw, sh), Rgba::BLACK);
            game.draw(&mut step_fb);
            let step_path = dir.join(format!("step_{step_idx:02}.png"));
            crate::headless::save_png(&step_fb, &step_path)?;
            step_screenshots.push(step_path.display().to_string());
        }
    }

    let (sw, sh) = game.screen_size();
    let mut fb = FrameBuffer::new(RenderConfig::new(sw, sh), Rgba::BLACK);
    game.draw(&mut fb);

    let screenshot_path = if let Some(path) = &opts.screenshot {
        crate::headless::save_png(&fb, path)?;
        Some(path.display().to_string())
    } else {
        None
    };
    let png_bytes = encode_png_bytes(&fb)?;
    let pixel_stats = analyze_framebuffer(&fb);

    // Capture the live in-memory state directly (slot-independent, zero disk I/O),
    // preferring live battle combatants & inventory whenever a battle is active.
    let captured_save = game.snapshot_save();

    let player = captured_save.player.clone();
    let flags: BTreeMap<String, bool> = captured_save
        .flags
        .iter()
        .map(|(k, v)| (k.clone(), *v))
        .collect();
    let vars: BTreeMap<String, SaveVar> = captured_save
        .vars
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let bag: BTreeMap<String, u32> = if let Some(live_battle) = game.battle() {
        live_battle
            .inventory()
            .iter()
            .map(|(k, v)| (k.clone(), *v))
            .collect()
    } else if let Some(inv) = captured_save.inventory.as_ref() {
        inv.iter().map(|(k, v)| (k.clone(), *v)).collect()
    } else {
        default_bag
    };

    let party = if let Some(live_battle) = game.battle() {
        live_battle
            .party()
            .iter()
            .map(|c| PartyMemberSnapshot {
                id: c.id.clone(),
                name: c.name.clone(),
                hp: c.hp,
                max_hp: c.max_hp,
                mp: c.mp,
                max_mp: c.max_mp,
                level: c.level,
                exp: c.exp,
                status: c.status.clone(),
                equipment: c.equipment.clone(),
            })
            .collect()
    } else {
        game.live_party_info()
            .into_iter()
            .map(|m| PartyMemberSnapshot {
                id: m.id,
                name: m.name,
                hp: m.hp,
                max_hp: m.max_hp,
                mp: m.mp,
                max_mp: m.max_mp,
                level: m.level,
                exp: m.exp,
                status: m.status,
                equipment: m.equipment,
            })
            .collect()
    };

    let save_snapshot = PlaytestSnapshot {
        map: game.current_map_id().map(str::to_string),
        player,
        money: game.money(),
        flags,
        vars,
        party,
        bag,
        active_dialogue: game.dialogue_text().map(str::to_string),
        choice_options: game.choice_options().map(|opts| opts.to_vec()),
        in_battle: game.battle().is_some(),
        whiteout_active: game.whiteout_active(),
    };

    let report = PlaytestReport {
        frames_executed,
        screenshot_path,
        step_screenshots,
        pixel_stats,
        save_snapshot,
    };
    Ok((report, png_bytes))
}

/// Convenience wrapper returning only the [`PlaytestReport`].
#[cfg(not(target_arch = "wasm32"))]
pub fn run_playtest(project: LoadedProject, opts: &PlaytestOptions) -> Result<PlaytestReport> {
    let (report, _) = run_playtest_with_frame(project, opts)?;
    Ok(report)
}

