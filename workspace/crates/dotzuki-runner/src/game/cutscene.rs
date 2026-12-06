//! Overworld cutscene commands, live NPC actors, object visibility toggles,
//! and overhead emotion bubbles for [`RunnerGame`].

use std::collections::{HashSet, VecDeque};

use dotzuki_engine::overworld::actor::{frame_col, OverworldActor, OverworldCollision};
use dotzuki_engine::overworld::types::Direction;
use dotzuki_engine::render::{FrameBuffer, Rgba};
use dotzuki_engine_script::command::CommandResult;
use dotzuki_renderer::embedded_font;

use super::{direction_delta, npc_palette, parse_facing, Mode, RunnerGame};
use crate::map::{NpcDef, RuntimeMap};
use crate::scene::SceneVm;

/// Frames an overhead `showEmotionBubble` stays visible before resolving.
pub(crate) const EMOTION_FRAMES: u16 = 24;

/// Collision view that allows scripted cutscene steps to traverse any in-bounds
/// tile so authored choreography never deadlocks on map or NPC tiles.
struct UnblockedCollision;

impl OverworldCollision for UnblockedCollision {
    fn is_blocked(&self, _x: i32, _y: i32) -> bool {
        false
    }
}

/// Live runtime state of one placed NPC on the currently loaded map.
#[derive(Debug, Clone)]
pub(crate) struct NpcLiveState {
    pub actor: OverworldActor,
    pub frame_override: Option<u8>,
    pub walk_steps: VecDeque<Direction>,
    pub emotion: Option<(String, u16)>,
}

impl NpcLiveState {
    pub fn from_def(def: &NpcDef, tile: i32) -> Self {
        let mut actor = OverworldActor::new(def.x, def.y, tile);
        actor.set_facing(parse_facing(&def.facing));
        Self {
            actor,
            frame_override: None,
            walk_steps: VecDeque::new(),
            emotion: None,
        }
    }

    pub fn is_busy(&self) -> bool {
        self.actor.is_moving() || !self.walk_steps.is_empty()
    }
}

/// What a blocking cutscene step is waiting on before resuming the scene VM.
pub(crate) enum CutsceneKind {
    PlayerWalk {
        steps: VecDeque<Direction>,
    },
    NpcWalk {
        npc_index: usize,
    },
    Follow {
        npc_index: usize,
        player_steps: VecDeque<Direction>,
    },
    Emotion {
        frames_left: u16,
    },
}

/// Suspended scene state during scripted movement or an emotion bubble.
pub(crate) struct CutsceneState {
    pub engine: SceneVm,
    pub kind: CutsceneKind,
}

impl RunnerGame {
    /// Build fresh live NPC actors for `map`.
    pub(crate) fn init_npc_states(map: &RuntimeMap) -> Vec<NpcLiveState> {
        let tile = map.tile_size().0 as i32;
        map.objects()
            .npcs
            .iter()
            .map(|def| NpcLiveState::from_def(def, tile))
            .collect()
    }

    /// Whether any NPC is currently walking in the background or showing an
    /// overhead emotion bubble (disables retained static-map reuse that frame).
    #[inline]
    pub(crate) fn has_dynamic_overworld_fx(&self) -> bool {
        self.has_active_npc_fx
    }

    /// Persistent key for an NPC's per-map index/id visibility override.
    fn npc_id_key(map_id: &str, npc_id: u32) -> String {
        format!("{map_id}#{npc_id}")
    }

    /// Whether NPC `index` on the current map is visible (and collidable/talkable).
    pub(crate) fn is_npc_visible(&self, index: usize) -> bool {
        let Some(map) = &self.map else {
            return false;
        };
        let Some(npc) = map.objects().npcs.get(index) else {
            return false;
        };
        Self::npc_visible_in(map.id(), npc, &self.object_states)
    }

    pub(crate) fn npc_visible_in(
        map_id: &str,
        npc: &NpcDef,
        object_states: &std::collections::HashMap<String, bool>,
    ) -> bool {
        if object_states.is_empty() {
            return !npc.hidden;
        }
        if !npc.toggle.is_empty() {
            if let Some(&vis) = object_states.get(&npc.toggle) {
                return vis;
            }
        }
        if !npc.name.is_empty() {
            if let Some(&vis) = object_states.get(&npc.name) {
                return vis;
            }
        }
        let key = Self::npc_id_key(map_id, npc.id);
        if let Some(&vis) = object_states.get(&key) {
            return vis;
        }
        !npc.hidden
    }

    /// Current tile of NPC `index` (live actor position, falling back to sidecar).
    pub(crate) fn npc_tile(&self, index: usize) -> Option<(i32, i32)> {
        if !self.is_npc_visible(index) {
            return None;
        }
        if let Some(state) = self.npc_states.get(index) {
            return Some(state.actor.tile());
        }
        self.map
            .as_ref()?
            .objects()
            .npcs
            .get(index)
            .map(|n| (n.x, n.y))
    }

    /// Resolve an NPC identifier (`name`, `toggle`, or numeric `id`) on the current map.
    pub(crate) fn find_npc_index(&self, ident: &str) -> Option<usize> {
        let map = self.map.as_ref()?;
        let npcs = &map.objects().npcs;
        npcs.iter()
            .position(|n| !n.name.is_empty() && n.name == ident)
            .or_else(|| {
                npcs.iter()
                    .position(|n| !n.toggle.is_empty() && n.toggle == ident)
            })
            .or_else(|| {
                ident
                    .parse::<u32>()
                    .ok()
                    .and_then(|id| npcs.iter().position(|n| n.id == id))
            })
    }

    /// Toggle visibility by numeric `object_index` (`showObject` / `hideObject`).
    /// Matches `npc.id == object_index` first, else 1-based slot index.
    pub(crate) fn set_object_visible_by_index(&mut self, object_index: u8, visible: bool) {
        let Some(map) = &self.map else {
            return;
        };
        let map_id = map.id().to_string();
        let npcs = &map.objects().npcs;
        let idx = npcs
            .iter()
            .position(|n| n.id == u32::from(object_index))
            .or_else(|| {
                object_index
                    .checked_sub(1)
                    .map(usize::from)
                    .filter(|&i| i < npcs.len())
            });
        if let Some(i) = idx {
            let npc = &npcs[i];
            let toggle = npc.toggle.clone();
            let id = npc.id;
            self.object_states
                .insert(Self::npc_id_key(&map_id, id), visible);
            if !toggle.is_empty() {
                self.object_states.insert(toggle, visible);
            }
            self.retained.invalidate();
        } else {
            self.object_states
                .insert(Self::npc_id_key(&map_id, u32::from(object_index)), visible);
        }
    }

    /// Toggle visibility by string `toggle_id` (`showObjectByName` / `hideObjectByName`).
    pub(crate) fn set_object_visible_by_name(&mut self, toggle_id: &str, visible: bool) {
        if toggle_id.is_empty() {
            return;
        }
        self.object_states.insert(toggle_id.to_string(), visible);
        if let Some(idx) = self.find_npc_index(toggle_id) {
            if let Some(map) = &self.map {
                let map_id = map.id().to_string();
                let id = map.objects().npcs[idx].id;
                self.object_states
                    .insert(Self::npc_id_key(&map_id, id), visible);
            }
        }
        self.retained.invalidate();
    }

    /// Advance background NPC walk queues and emotion timers by one frame.
    #[inline]
    pub(crate) fn tick_npc_actors(&mut self) {
        if !self.has_active_npc_fx {
            return;
        }
        let mut changed = false;
        let mut still_active = false;
        if let Some((_, frames)) = &mut self.player_emotion {
            *frames = frames.saturating_sub(1);
            if *frames == 0 {
                self.player_emotion = None;
            } else {
                still_active = true;
            }
            changed = true;
        }
        for state in &mut self.npc_states {
            if let Some((_, frames)) = &mut state.emotion {
                *frames = frames.saturating_sub(1);
                if *frames == 0 {
                    state.emotion = None;
                } else {
                    still_active = true;
                }
                changed = true;
            }
            if state.actor.is_moving() {
                state.actor.update(None, &UnblockedCollision);
                changed = true;
                if state.actor.is_moving() || !state.walk_steps.is_empty() {
                    still_active = true;
                }
            } else if let Some(dir) = state.walk_steps.pop_front() {
                state.frame_override = None;
                state.actor.update(Some(dir), &UnblockedCollision);
                changed = true;
                still_active = true;
            }
        }
        self.has_active_npc_fx = still_active;
        if changed {
            self.retained.invalidate();
        }
    }

    /// Advance a blocking [`Mode::Cutscene`] one frame.
    pub(crate) fn update_cutscene(&mut self, mut state: CutsceneState) {
        let done = match &mut state.kind {
            CutsceneKind::PlayerWalk { steps } => {
                if self.actor.is_moving() {
                    if let Some((tx, ty)) = self.actor.update(None, &UnblockedCollision) {
                        self.apply_stairs(tx, ty);
                    }
                }
                if !self.actor.is_moving() {
                    if let Some(dir) = steps.pop_front() {
                        if let Some((tx, ty)) = self.actor.update(Some(dir), &UnblockedCollision) {
                            self.apply_stairs(tx, ty);
                        }
                    }
                }
                self.retained.invalidate();
                !self.actor.is_moving() && steps.is_empty()
            }
            CutsceneKind::NpcWalk { npc_index } => !self
                .npc_states
                .get(*npc_index)
                .is_some_and(NpcLiveState::is_busy),
            CutsceneKind::Follow {
                npc_index,
                player_steps,
            } => {
                if self.actor.is_moving() {
                    if let Some((tx, ty)) = self.actor.update(None, &UnblockedCollision) {
                        self.apply_stairs(tx, ty);
                    }
                }
                if !self.actor.is_moving() {
                    if let Some(dir) = player_steps.pop_front() {
                        if let Some((tx, ty)) = self.actor.update(Some(dir), &UnblockedCollision) {
                            self.apply_stairs(tx, ty);
                        }
                    }
                }
                self.retained.invalidate();
                let npc_busy = self
                    .npc_states
                    .get(*npc_index)
                    .is_some_and(NpcLiveState::is_busy);
                !npc_busy && !self.actor.is_moving() && player_steps.is_empty()
            }
            CutsceneKind::Emotion { frames_left } => {
                *frames_left = frames_left.saturating_sub(1);
                *frames_left == 0
            }
        };

        if done {
            let mut engine = state.engine;
            let cmd = self.signal(&mut engine, CommandResult::Void);
            self.pump(engine, cmd, false);
        } else {
            self.mode = Mode::Cutscene(Box::new(state));
        }
    }

    /// Queue waypoints onto NPC `index`, clearing any static frame override.
    pub(crate) fn queue_npc_steps(&mut self, index: usize, steps: VecDeque<Direction>) {
        if let Some(state) = self.npc_states.get_mut(index) {
            state.frame_override = None;
            if !steps.is_empty() {
                self.has_active_npc_fx = true;
            }
            state.walk_steps = steps;
            self.retained.invalidate();
        }
    }

    /// Shortest grid path from `start` to `goal` on the current map (ignoring
    /// `ignore_npc`), falling back to direct Manhattan steps when obstructed.
    pub(crate) fn shortest_or_manhattan_steps(
        &self,
        start: (i32, i32),
        goal: (i32, i32),
        ignore_npc: Option<usize>,
    ) -> VecDeque<Direction> {
        if start == goal {
            return VecDeque::new();
        }
        if let Some(map) = &self.map {
            let (w, h) = (map.width() as i32, map.height() as i32);
            if goal.0 >= 0 && goal.1 >= 0 && goal.0 < w && goal.1 < h {
                let mut visited = HashSet::new();
                let mut parent: std::collections::HashMap<(i32, i32), ((i32, i32), Direction)> =
                    std::collections::HashMap::new();
                let mut q = VecDeque::new();
                visited.insert(start);
                q.push_back(start);
                let dirs = [
                    Direction::Up,
                    Direction::Down,
                    Direction::Left,
                    Direction::Right,
                ];
                while let Some(cur) = q.pop_front() {
                    if cur == goal {
                        let mut out = VecDeque::new();
                        let mut p = goal;
                        while let Some(&(prev, dir)) = parent.get(&p) {
                            out.push_front(dir);
                            p = prev;
                            if p == start {
                                break;
                            }
                        }
                        return out;
                    }
                    for dir in dirs {
                        let (dx, dy) = direction_delta(dir);
                        let next = (cur.0 + dx, cur.1 + dy);
                        if next.0 < 0 || next.1 < 0 || next.0 >= w || next.1 >= h {
                            continue;
                        }
                        if visited.contains(&next) {
                            continue;
                        }
                        let npc_blocked = (0..self.npc_states.len()).any(|i| {
                            Some(i) != ignore_npc && self.npc_tile(i) == Some(next) && next != goal
                        });
                        if (map.is_blocked(next.0, next.1) && next != goal) || npc_blocked {
                            continue;
                        }
                        visited.insert(next);
                        parent.insert(next, (cur, dir));
                        q.push_back(next);
                    }
                }
            }
        }
        manhattan_steps(start, &[(goal.0, goal.1)])
    }

    /// Draw all visible NPCs and any active overhead emotion bubbles.
    pub(crate) fn draw_live_npcs(&self, fb: &mut FrameBuffer, cam_x: i32, cam_y: i32) {
        let Some(map) = &self.map else {
            return;
        };
        let tile = map.tile_size().0 as i32;
        for (i, npc) in map.objects().npcs.iter().enumerate() {
            if !self.is_npc_visible(i) {
                continue;
            }
            let (sx, sy, facing, col, emotion) = match self.npc_states.get(i) {
                Some(state) => {
                    let sx = state.actor.px().round() as i32 - cam_x;
                    let sy = state.actor.py().round() as i32 - cam_y;
                    let cols = self
                        .npc_sprites
                        .get(&npc.sprite)
                        .map_or(3, |sheet| sheet.cols);
                    let col = state.frame_override.map_or_else(
                        || frame_col(state.actor.locomotion(), state.actor.step_phase(), cols),
                        |f| u32::from(f) % cols.max(1),
                    );
                    (sx, sy, state.actor.facing(), col, state.emotion.as_ref())
                }
                None => (
                    npc.x * tile - cam_x,
                    npc.y * tile - cam_y,
                    parse_facing(&npc.facing),
                    0,
                    None,
                ),
            };

            if let Some(sheet) = self.npc_sprites.get(&npc.sprite) {
                let row = match facing {
                    Direction::Down => 0,
                    Direction::Up => 1,
                    Direction::Left => 2,
                    Direction::Right => 3,
                };
                let row = if row < sheet.rows { row } else { 0 };
                sheet.draw_on_tile(fb, row, col, sx, sy, tile);
            } else {
                let colors = npc_palette(npc.id);
                super::draw_person(fb, sx, sy, tile, facing, &colors);
            }

            if let Some((kind, _)) = emotion {
                draw_emotion_bubble(fb, sx, sy, tile, kind);
            }
        }
    }

    /// Draw the player's overhead emotion bubble when active.
    pub(crate) fn draw_player_emotion(&self, fb: &mut FrameBuffer, cam_x: i32, cam_y: i32) {
        let Some((kind, _)) = &self.player_emotion else {
            return;
        };
        let tile = self.map.as_ref().map_or(16, |m| m.tile_size().0 as i32);
        let sx = self.actor.px().round() as i32 - cam_x;
        let sy = self.actor.py().round() as i32 - cam_y;
        draw_emotion_bubble(fb, sx, sy, tile, kind);
    }
}

/// Convert waypoint coordinates `(x, y)` into unit cardinal steps starting at `origin`.
pub(crate) fn waypoint_steps(origin: (i32, i32), path: &[(u8, u8)]) -> VecDeque<Direction> {
    let points: Vec<(i32, i32)> = path
        .iter()
        .map(|&(x, y)| (i32::from(x), i32::from(y)))
        .collect();
    manhattan_steps(origin, &points)
}

/// Convert cumulative `(dx, dy)` relative deltas into unit cardinal steps.
pub(crate) fn relative_delta_steps(steps: &[(i16, i16)]) -> VecDeque<Direction> {
    let mut out = VecDeque::new();
    for &(dx, dy) in steps {
        push_axis_steps(&mut out, i32::from(dx), Direction::Right, Direction::Left);
        push_axis_steps(&mut out, i32::from(dy), Direction::Down, Direction::Up);
    }
    out
}

fn manhattan_steps(mut cur: (i32, i32), waypoints: &[(i32, i32)]) -> VecDeque<Direction> {
    let mut out = VecDeque::new();
    for &(wx, wy) in waypoints {
        push_axis_steps(&mut out, wx - cur.0, Direction::Right, Direction::Left);
        push_axis_steps(&mut out, wy - cur.1, Direction::Down, Direction::Up);
        cur = (wx, wy);
    }
    out
}

fn push_axis_steps(out: &mut VecDeque<Direction>, delta: i32, pos: Direction, neg: Direction) {
    let dir = if delta >= 0 { pos } else { neg };
    for _ in 0..delta.unsigned_abs() {
        out.push_back(dir);
    }
}

/// Direction from `from` facing toward `to`.
pub(crate) fn direction_toward(from: (i32, i32), to: (i32, i32)) -> Direction {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    if dx.abs() > dy.abs() {
        if dx >= 0 {
            Direction::Right
        } else {
            Direction::Left
        }
    } else if dy < 0 {
        Direction::Up
    } else {
        Direction::Down
    }
}

/// Draw a 14×13 bordered white speech bubble above `(sx, sy)` with a crisp symbol.
fn draw_emotion_bubble(fb: &mut FrameBuffer, sx: i32, sy: i32, tile: i32, emotion: &str) {
    let bw = 14i32;
    let bh = 12i32;
    let bx = sx + (tile - bw) / 2;
    let by = sy - bh - 2;
    let (w, h) = (fb.width as i32, fb.height as i32);
    let border = Rgba::rgb(0x20, 0x20, 0x28);
    let fill = Rgba::rgb(0xF8, 0xF8, 0xF8);

    for dy in 0..bh {
        for dx in 0..bw {
            let (px, py) = (bx + dx, by + dy);
            if px < 0 || py < 0 || px >= w || py >= h {
                continue;
            }
            let is_edge = dx == 0 || dx == bw - 1 || dy == 0 || dy == bh - 1;
            fb.set_pixel(px as u32, py as u32, if is_edge { border } else { fill });
        }
    }
    let lower = emotion.trim().to_ascii_lowercase();
    let label = match lower.as_str() {
        "!" | "exclamation" | "shock" | "surprise" => "!",
        "?" | "question" | "confused" => "?",
        "..." | "silence" | "dots" => "..",
        "heart" | "love" | "<3" => "<3",
        "music" | "note" => "~",
        "angry" | "mad" => "#",
        "sweat" => ";",
        other if !other.is_empty() => {
            let end = other
                .char_indices()
                .nth(2)
                .map_or(other.len(), |(idx, _)| idx);
            &other[..end]
        }
        _ => "!",
    };
    let tw = embedded_font::measure_text(label) as i32;
    let tx = (bx + (bw - tw) / 2).max(0);
    let ty = (by + 1).max(0);
    if tx < w && ty < h {
        embedded_font::draw_text(label, tx as u32, ty as u32, Rgba::rgb(0x18, 0x18, 0x20), fb);
    }
}
