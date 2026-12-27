// Fragment included at `game` module scope via `runtime/mod.rs`.
const NAVIGATION_NODE_LIMIT: usize = 16_384;

impl RunnerGame {
    /// Request a walk to a framebuffer pixel (origin at top left). UI states and
    /// pixels outside the game frame are ignored. Resolve world coordinates now,
    /// so subsequent camera movement cannot shift the clicked destination.
    /// `true` means accepted for planning; an unreachable tile flashes red.
    pub fn click_to_move(&mut self, x: f32, y: f32) -> bool {
        if self.host.modal() || self.host.device.editing() || !self.host.device.active() {
            return false;
        }
        let Some((tx, ty)) = self.pixel_tile(x, y) else {
            return false;
        };
        self.walk_to_tile(tx, ty)
    }

    /// The NPC's tile when a framebuffer pointer targets it during exploration.
    pub fn npc_at_pixel(&self, x: f32, y: f32) -> Option<(i32, i32)> {
        if !matches!(self.mode, Mode::Overworld) || self.transition.is_some() {
            return None;
        }
        let tile = self.pixel_tile(x, y)?;
        (0..self.npc_states.len())
            .any(|i| self.npc_tile(i) == Some(tile))
            .then_some(tile)
    }

    fn pixel_tile(&self, x: f32, y: f32) -> Option<(i32, i32)> {
        if !(0.0..self.screen_w as f32).contains(&x) || !(0.0..self.screen_h as f32).contains(&y) {
            return None;
        }
        // Match draw(): rounded camera translation, no world zoom in the runner.
        let (tw, th) = self.map.as_ref()?.tile_size();
        let tx = ((x + self.camera.position.x.round()) / tw as f32).floor() as i32;
        let ty = ((y + self.camera.position.y.round()) / th as f32).floor() as i32;
        Some((tx, ty))
    }

    /// Request a walk to an absolute tile on the current map.
    pub fn walk_to_tile(&mut self, tx: i32, ty: i32) -> bool {
        if !matches!(self.mode, Mode::Overworld) || self.transition.is_some() {
            return false;
        }
        let Some(map) = &self.map else { return false };
        let in_map = tx >= 0 && ty >= 0 && tx < map.width() as i32 && ty < map.height() as i32;
        if !in_map {
            return false;
        }
        self.cancel_navigation();
        self.pending_destination = Some((tx, ty));
        true
    }

    fn adjacent_facing(&self, x: i32, y: i32) -> Option<Direction> {
        if self.actor.is_moving() {
            return None;
        }
        let (px, py) = self.actor.tile();
        match (x.saturating_sub(px), y.saturating_sub(py)) {
            (0, -1) => Some(Direction::Up),
            (0, 1) => Some(Direction::Down),
            (-1, 0) => Some(Direction::Left),
            (1, 0) => Some(Direction::Right),
            _ => None,
        }
    }

    /// Turn to an adjacent NPC and initiate the same conversation as the A button.
    pub fn interact_at(&mut self, x: i32, y: i32) -> bool {
        if !matches!(self.mode, Mode::Overworld) || self.transition.is_some() {
            return false;
        }
        let Some(facing) = self.adjacent_facing(x, y) else {
            return false;
        };
        let Some(index) = (0..self.npc_states.len()).find(|&i| self.npc_tile(i) == Some((x, y)))
        else {
            return false;
        };
        self.cancel_navigation();
        self.actor.set_facing(facing);
        self.talk_to(index);
        true
    }

    /// Cancel queued and active navigation; a started tile step still completes.
    #[inline]
    pub fn cancel_navigation(&mut self) {
        if self.pending_destination.is_some()
            || self.navigation_failure.is_some()
            || self.navigation.goal().is_some()
        {
            self.navigation.cancel();
            self.pending_destination = None;
            self.navigation_failure = None;
        }
    }

    /// Requested or active tile destination, excluding rejected destinations.
    pub fn navigation_target(&self) -> Option<(i32, i32)> {
        self.pending_destination
            .or_else(|| self.navigation.goal().map(|n| (n.x, n.y)))
    }

    fn navigation_direction(&mut self) -> Option<Direction> {
        // tile() is already the next tile while moving. Wait for the completed
        // step and its stairs/events before planning a replacement route.
        if self.actor.is_moving() {
            return None;
        }
        let map = self.map.as_ref()?;
        let (x, y) = self.actor.tile();
        let current = NavNode {
            x,
            y,
            level: self.actor.elevation(),
        };
        let world = NavigationView {
            map,
            npc_states: &self.npc_states,
            object_states: &self.object_states,
            start: current,
        };
        if let Some((x, y)) = self.pending_destination.take() {
            let goal = NavNode {
                x,
                y,
                level: if (x, y) == (current.x, current.y) {
                    current.level
                } else {
                    stair_level(map, current.level, x, y)
                },
            };
            if self
                .navigation
                .navigate_to(&world, current, goal, NAVIGATION_NODE_LIMIT)
                .is_err()
            {
                self.navigation_failure = Some((x, y, 45));
                return None;
            }
        }
        let goal = self.navigation.goal();
        match self
            .navigation
            .next_direction(&world, current, NAVIGATION_NODE_LIMIT)
        {
            Ok(direction) => direction,
            Err(_) => {
                self.navigation_failure = goal.map(|n| (n.x, n.y, 45));
                None
            }
        }
    }

    fn navigation_marker(&self) -> Option<((i32, i32), Rgba)> {
        self.navigation_failure
            .map(|(x, y, _)| ((x, y), Rgba::rgb(255, 80, 80)))
            .or_else(|| {
                self.navigation_target()
                    .map(|p| (p, Rgba::rgb(255, 230, 100)))
            })
    }

    fn draw_navigation_marker(&self, fb: &mut FrameBuffer, cam_x: i32, cam_y: i32) {
        let Some(map) = &self.map else { return };
        let Some(((x, y), color)) = self.navigation_marker() else {
            return;
        };
        let (tw, th) = map.tile_size();
        let (left, top) = (x * tw as i32 - cam_x, y * th as i32 - cam_y);
        for dx in 2..tw as i32 - 2 {
            for dy in [2, th as i32 - 3] {
                fb.set_pixel((left + dx) as u32, (top + dy) as u32, color);
            }
        }
        for dy in 2..th as i32 - 2 {
            for dx in [2, tw as i32 - 3] {
                fb.set_pixel((left + dx) as u32, (top + dy) as u32, color);
            }
        }
    }
}
