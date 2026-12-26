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
    pub move_timer: u16,
    pub patrol_idx: usize,
    pub auto_steps: u32,
    /// Set when an automatic `sightRange` encounter failed to start its storyline,
    /// suppressing repeated automatic `"!"` approaches while the player remains in
    /// sight (manual `A`-button retries still run) and clearing once out of sight.
    pub sight_suppressed: bool,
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
            move_timer: 0,
            patrol_idx: 0,
            auto_steps: 0,
            sight_suppressed: false,
        }
    }

    pub fn is_busy(&self) -> bool {
        self.actor.is_moving() || !self.walk_steps.is_empty()
    }
}

/// Active line-of-sight trainer approach sequence (`sightRange` encounter):
/// displays `"!"` alert bubble, walks the NPC up adjacent to the player, then
/// triggers the NPC's storyline.
pub(crate) struct ApproachState {
    pub npc_index: usize,
    pub alert_frames: u16,
    pub approach_steps: VecDeque<Direction>,
    pub sight_flag_rollback: Option<(String, Option<bool>)>,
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
    pub fn npc_tile(&self, index: usize) -> Option<(i32, i32)> {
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
                if state.actor.is_moving()
                    || !state.walk_steps.is_empty()
                    || state.actor.locomotion()
                        != dotzuki_engine::overworld::actor::Locomotion::Idle
                {
                    still_active = true;
                }
            } else if let Some(dir) = state.walk_steps.pop_front() {
                state.frame_override = None;
                state.actor.update(Some(dir), &UnblockedCollision);
                changed = true;
                still_active = true;
            } else if state.actor.locomotion() != dotzuki_engine::overworld::actor::Locomotion::Idle
            {
                // Advance stationary NPCs through `OverworldActor`'s `IDLE_GRACE`
                // frames after arrival so wandering/patrolling and scripted NPCs
                // settle back to their neutral idle column and invalidate retained draws.
                state.actor.update(None, &UnblockedCollision);
                changed = true;
                if state.actor.locomotion() != dotzuki_engine::overworld::actor::Locomotion::Idle {
                    still_active = true;
                }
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

    /// Tick autonomous NPC movement (`"wander"` / `"patrol"`) during free overworld roam.
    /// Uses a pure deterministic hash for `"wander"` so `overworld_rng` (random
    /// encounter byte scripts) is never perturbed.
    pub(crate) fn tick_autonomous_npcs(&mut self) {
        let Some(map) = &self.map else {
            return;
        };
        let player_tile = self.actor.tile();
        let npc_count = map.objects().npcs.len();
        let mut actions: Vec<(usize, Direction, Option<usize>)> = Vec::new();
        let mut reserved_tiles: HashSet<(i32, i32)> = HashSet::new();

        for i in 0..npc_count {
            if !self.is_npc_visible(i) {
                continue;
            }
            let Some(npc) = map.objects().npcs.get(i) else {
                continue;
            };
            let mode = npc.movement.trim();
            if mode.is_empty() || mode.eq_ignore_ascii_case("still") {
                continue;
            }
            let interval = npc.move_interval.max(12);
            let (cur, auto_steps, patrol_idx) = {
                let Some(state) = self.npc_states.get_mut(i) else {
                    continue;
                };
                if state.is_busy() {
                    continue;
                }
                state.move_timer = state.move_timer.saturating_add(1);
                if state.move_timer < interval {
                    continue;
                }
                if mode.eq_ignore_ascii_case("wander") {
                    state.move_timer = 0;
                    state.auto_steps = state.auto_steps.wrapping_add(1);
                }
                (state.actor.tile(), state.auto_steps, state.patrol_idx)
            };
            if mode.eq_ignore_ascii_case("wander") {
                let hash = npc
                    .id
                    .wrapping_mul(0x9E37_79B9)
                    .wrapping_add(auto_steps.wrapping_mul(0x85EB_CA6B))
                    .wrapping_add(self.frame_count as u32);
                let dirs = [
                    Direction::Down,
                    Direction::Left,
                    Direction::Up,
                    Direction::Right,
                ];
                let radius = npc.radius.max(0);
                let start_d = (hash as usize) % 4;
                let mut chosen = None;
                for off in 0..4 {
                    let dir = dirs[(start_d + off) % 4];
                    let (dx, dy) = direction_delta(dir);
                    let next = (cur.0 + dx, cur.1 + dy);
                    if (next.0 - npc.x).abs() > radius || (next.1 - npc.y).abs() > radius {
                        continue;
                    }
                    if !reserved_tiles.contains(&next)
                        && self.tile_free_for_npc(i, next, player_tile)
                    {
                        reserved_tiles.insert(next);
                        chosen = Some(dir);
                        break;
                    }
                }
                if let Some(dir) = chosen {
                    actions.push((i, dir, None));
                }
            } else if mode.eq_ignore_ascii_case("patrol") && !npc.patrol.is_empty() {
                let len = npc.patrol.len();
                let mut idx = patrol_idx % len;
                if cur == npc.patrol[idx] {
                    idx = (idx + 1) % len;
                    if let Some(state) = self.npc_states.get_mut(i) {
                        state.patrol_idx = idx;
                    }
                }
                let wp = npc.patrol[idx];
                if cur != wp {
                    let dir = direction_toward(cur, wp);
                    let (dx, dy) = direction_delta(dir);
                    let next = (cur.0 + dx, cur.1 + dy);
                    if !reserved_tiles.contains(&next)
                        && self.tile_free_for_npc(i, next, player_tile)
                    {
                        reserved_tiles.insert(next);
                        if let Some(state) = self.npc_states.get_mut(i) {
                            state.move_timer = 0;
                        }
                        actions.push((i, dir, Some(idx)));
                    }
                }
            }
        }

        for (i, dir, new_patrol) in actions {
            if let Some(state) = self.npc_states.get_mut(i) {
                if let Some(pidx) = new_patrol {
                    state.patrol_idx = pidx;
                }
                state.frame_override = None;
                state.actor.update(Some(dir), &UnblockedCollision);
                self.has_active_npc_fx = true;
                self.retained.invalidate();
            }
        }
    }

    fn tile_free_for_npc(
        &self,
        npc_index: usize,
        tile: (i32, i32),
        player_tile: (i32, i32),
    ) -> bool {
        let Some(map) = &self.map else {
            return false;
        };
        if tile == player_tile || map.is_blocked(tile.0, tile.1) {
            return false;
        }
        if map
            .objects()
            .warps
            .iter()
            .any(|w| (w.x, w.y) == tile && !w.dest_map.is_empty())
        {
            return false;
        }
        !(0..map.objects().npcs.len()).any(|j| j != npc_index && self.npc_tile(j) == Some(tile))
    }

    /// Flag key tracking whether a sight-enabled NPC (`sightRange > 0`) at
    /// `npc_index` on `map_id` has already engaged the player.
    ///
    /// Explicit `sightFlag` values are returned verbatim (so authored trainers
    /// can intentionally share a flag). Generated fallback flags keep the
    /// legacy `__los_{map_id}_{id}` name when `npc.id` is unique on the map and
    /// append `_idx_{npc_index}` when two or more NPCs share `npc.id` so one
    /// NPC's interaction never suppresses another duplicate-ID NPC's encounter.
    pub(crate) fn npc_sight_flag_name(
        map_id: &str,
        npc_index: usize,
        npc: &crate::map::NpcDef,
        npcs: &[crate::map::NpcDef],
    ) -> Option<String> {
        if npc.sight_range <= 0 {
            return None;
        }
        if !npc.sight_flag.trim().is_empty() {
            return Some(npc.sight_flag.trim().to_string());
        }
        let duplicate_id = npcs
            .iter()
            .enumerate()
            .any(|(idx, other)| idx != npc_index && other.id == npc.id);
        if duplicate_id {
            Some(format!("__los_{map_id}_{}_idx_{npc_index}", npc.id))
        } else {
            Some(format!("__los_{map_id}_{}", npc.id))
        }
    }

    /// Return `Some((flag_name, facing, approach_steps))` when visible NPC `index`
    /// has `sightRange > 0` and unobstructed line of sight to `player_tile`.
    fn npc_sight_ray_hit(
        &self,
        index: usize,
        map_id: &str,
        player_tile: (i32, i32),
        npc_count: usize,
    ) -> Option<(String, Direction, usize)> {
        if !self.is_npc_visible(index) {
            return None;
        }
        let map = self.map.as_ref()?;
        let npcs = &map.objects().npcs;
        let npc = npcs.get(index)?;
        let flag_name = Self::npc_sight_flag_name(map_id, index, npc, npcs)?;
        let state = self.npc_states.get(index)?;
        let npc_tile = state.actor.tile();
        let facing = state.actor.facing();
        let (dx, dy) = direction_delta(facing);
        for dist in 1..=npc.sight_range {
            let probe = (npc_tile.0 + dx * dist, npc_tile.1 + dy * dist);
            if probe == player_tile {
                return Some((flag_name, facing, (dist - 1) as usize));
            }
            if map.is_blocked(probe.0, probe.1)
                || map
                    .objects()
                    .warps
                    .iter()
                    .any(|w| (w.x, w.y) == probe && !w.dest_map.is_empty())
                || (0..npc_count).any(|j| j != index && self.npc_tile(j) == Some(probe))
            {
                break;
            }
        }
        None
    }

    /// Check if any visible NPC with `sightRange > 0` currently has unobstructed
    /// line-of-sight to the stationary player; if so, mark its sight flag, show
    /// an `"!"` bubble, and start [`Mode::Approach`].
    pub(crate) fn check_line_of_sight_encounters(&mut self) -> bool {
        if !self.has_sight_npcs || self.actor.is_moving() || self.transition.is_some() {
            return false;
        }
        let Some(map) = &self.map else {
            return false;
        };
        let player_tile = self.actor.tile();
        let npc_count = map.objects().npcs.len();

        let mut spotted: Option<(usize, String, Direction, usize)> = None;
        for i in 0..npc_count {
            let map_id = self.map.as_ref().map_or("", RuntimeMap::id);
            let Some((flag_name, facing, step_count)) =
                self.npc_sight_ray_hit(i, map_id, player_tile, npc_count)
            else {
                // Once the player is no longer in this NPC's line of sight, lift any
                // temporary failure suppression so re-entering sight can retry.
                if let Some(st) = self.npc_states.get_mut(i) {
                    st.sight_suppressed = false;
                }
                continue;
            };
            let is_busy_or_suppressed = self
                .npc_states
                .get(i)
                .is_none_or(|st| st.is_busy() || st.sight_suppressed);
            if is_busy_or_suppressed || self.flag(&flag_name) {
                continue;
            }
            if !self.npc_has_eligible_interaction(i) {
                continue;
            }
            spotted = Some((i, flag_name, facing, step_count));
            break;
        }

        let Some((npc_index, flag_name, facing, step_count)) = spotted else {
            return false;
        };
        let prev_flag = self.flags.get(&flag_name).copied();
        std::rc::Rc::make_mut(&mut self.flags).insert(flag_name.clone(), true);
        self.cancel_navigation();
        if let Some(state) = self.npc_states.get_mut(npc_index) {
            state.emotion = Some(("!".to_string(), EMOTION_FRAMES));
            self.has_active_npc_fx = true;
        }
        self.play_sfx_cue("confirm");
        self.retained.invalidate();
        let mut approach_steps = VecDeque::with_capacity(step_count);
        for _ in 0..step_count {
            approach_steps.push_back(facing);
        }
        self.mode = Mode::Approach(ApproachState {
            npc_index,
            alert_frames: EMOTION_FRAMES,
            approach_steps,
            sight_flag_rollback: Some((flag_name, prev_flag)),
        });
        true
    }

    /// Cancel an active [`Mode::Approach`] sequence (for example when hot-reload
    /// replaces the map's NPC list), restoring the pre-encounter `sightFlag`
    /// state and returning to `Mode::Overworld`.
    pub(crate) fn cancel_active_approach(&mut self) {
        if matches!(self.mode, Mode::Approach(_)) {
            if let Mode::Approach(state) = std::mem::replace(&mut self.mode, Mode::Overworld) {
                if let Some((flag_name, prev_flag)) = state.sight_flag_rollback {
                    match prev_flag {
                        Some(v) => {
                            std::rc::Rc::make_mut(&mut self.flags).insert(flag_name, v);
                        }
                        None => {
                            std::rc::Rc::make_mut(&mut self.flags).remove(&flag_name);
                        }
                    }
                }
            }
        }
    }

    /// Advance an active [`Mode::Approach`] sequence one frame.
    pub(crate) fn update_approach(&mut self, mut state: ApproachState) {
        if state.alert_frames > 0 {
            state.alert_frames -= 1;
            if state.alert_frames == 0 && !state.approach_steps.is_empty() {
                if let Some(mut cur_tile) = self.npc_tile(state.npc_index) {
                    let player_tile = self.actor.tile();
                    for &dir in &state.approach_steps {
                        let (dx, dy) = direction_delta(dir);
                        cur_tile = (cur_tile.0 + dx, cur_tile.1 + dy);
                        if !self.tile_free_for_npc(state.npc_index, cur_tile, player_tile) {
                            self.mode = Mode::Approach(state);
                            self.cancel_active_approach();
                            return;
                        }
                    }
                }
                let steps = std::mem::take(&mut state.approach_steps);
                self.queue_npc_steps(state.npc_index, steps);
            }
            self.mode = Mode::Approach(state);
            return;
        }
        let busy = self
            .npc_states
            .get(state.npc_index)
            .is_some_and(NpcLiveState::is_busy);
        if busy {
            self.mode = Mode::Approach(state);
            return;
        }
        if let Some(npc_tile) = self.npc_tile(state.npc_index) {
            let face = direction_toward(self.actor.tile(), npc_tile);
            self.actor.set_facing(face);
            self.retained.invalidate();
        }
        self.mode = Mode::Overworld;
        // Restore the pre-encounter `sight_flag` value while `talk_to` evaluates
        // `@trigger(..., after = ...)` eligibility; `talk_to` immediately re-arms
        // `sight_flag` before activating the chosen storyline (and leaves it rolled
        // back if activation fails), matching manual interaction route selection.
        if let Some((flag_name, prev_flag)) = state.sight_flag_rollback {
            match prev_flag {
                Some(v) => {
                    std::rc::Rc::make_mut(&mut self.flags).insert(flag_name, v);
                }
                None => {
                    std::rc::Rc::make_mut(&mut self.flags).remove(&flag_name);
                }
            }
        }
        if !self.talk_to(state.npc_index) {
            if let Some(npc_state) = self.npc_states.get_mut(state.npc_index) {
                npc_state.sight_suppressed = true;
            }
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
