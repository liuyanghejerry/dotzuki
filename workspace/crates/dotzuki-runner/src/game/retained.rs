//! Damage tracking for hosts that retain their previous RGBA frame.
use super::*;
use dotzuki_engine::render::DirtyRegion;
use std::borrow::Cow;

#[derive(Default)]
pub(super) struct RetainedDraw {
    pub(super) target: usize,
    previous: Option<VisualState<'static>>,
    scratch: Option<FrameBuffer>,
    cursor: Option<list::ListCursor>,
}

impl RetainedDraw {
    pub(super) fn invalidate(&mut self) {
        self.previous = None;
    }
}

#[derive(PartialEq)]
enum Overlay<'a> {
    None,
    Text(Cow<'a, str>),
    Choice(Cow<'a, str>, Cow<'a, [String]>, usize),
    RootMenu(usize),
    Panel(Panel, usize),
    SystemGui(system_ui::SystemScreenSlot, u64, SystemGuiKey<'a>),
}

#[derive(PartialEq)]
enum SystemGuiKey<'a> {
    Dialog(Cow<'a, str>, Option<Cow<'a, str>>),
    Choice(Cow<'a, str>, Cow<'a, [String]>, usize),
    Menu {
        view_disc: u8,
        cursor: usize,
        scroll: usize,
        party_member: usize,
        money: u32,
        note: Option<Cow<'a, str>>,
    },
    Shop {
        view_disc: u8,
        cursor: usize,
        money: u32,
        note: Option<Cow<'a, str>>,
    },
    Battle {
        in_menu: bool,
        cursor: usize,
        line: Option<Cow<'a, str>>,
        prompt: Cow<'a, str>,
        p_hp: u32,
        p_mp: u32,
        e_hp: u32,
    },
}

#[derive(Clone, Copy, PartialEq)]
enum Panel {
    Party,
    Bag,
    Target,
    Equip,
    SaveSlots,
    ConfirmOverwrite,
    Note,
    Shop,
    Battle,
}

impl<'a> Overlay<'a> {
    fn owned(self) -> Overlay<'static> {
        match self {
            Self::None => Overlay::None,
            Self::Text(text) => Overlay::Text(Cow::Owned(text.into_owned())),
            Self::Choice(text, options, cursor) => Overlay::Choice(
                Cow::Owned(text.into_owned()),
                Cow::Owned(options.into_owned()),
                cursor,
            ),
            Self::RootMenu(cursor) => Overlay::RootMenu(cursor),
            Self::Panel(panel, cursor) => Overlay::Panel(panel, cursor),
            Self::SystemGui(slot, rev, key) => Overlay::SystemGui(slot, rev, key.owned()),
        }
    }

    fn bounds(&self, touch_ui: bool, screen_w: u32, screen_h: u32) -> DirtyRegion {
        match self {
            Self::None => DirtyRegion::empty(),
            Self::Choice(..) | Self::RootMenu(_) if touch_ui => {
                touch::list_damage_for(matches!(self, Self::Choice(..)), screen_w, screen_h)
            }
            Self::Panel(..) | Self::SystemGui(..) => DirtyRegion::full(screen_w, screen_h),
            Self::Text(_) => {
                let dialog_area = dialog_area_for(screen_w, screen_h);
                DirtyRegion::new(0, (dialog_area.ty * 8) as i32, screen_w, dialog_area.th * 8)
            }
            Self::Choice(_, choices, cursor) => {
                let top = list::ListLayout::new_for(
                    choices,
                    *cursor,
                    list::Placement::AboveDialogue,
                    screen_w,
                    screen_h,
                )
                .area
                .ty * 8;
                DirtyRegion::new(0, top as i32, screen_w, screen_h.saturating_sub(top))
            }
            Self::RootMenu(_) => DirtyRegion::new(0, 8, screen_w, list::box_height(4) * 8),
        }
    }
}

impl SystemGuiKey<'_> {
    fn owned(self) -> SystemGuiKey<'static> {
        match self {
            Self::Dialog(text, portrait) => SystemGuiKey::Dialog(
                Cow::Owned(text.into_owned()),
                portrait.map(|p| Cow::Owned(p.into_owned())),
            ),
            Self::Choice(prompt, options, cursor) => SystemGuiKey::Choice(
                Cow::Owned(prompt.into_owned()),
                Cow::Owned(options.into_owned()),
                cursor,
            ),
            Self::Menu {
                view_disc,
                cursor,
                scroll,
                party_member,
                money,
                note,
            } => SystemGuiKey::Menu {
                view_disc,
                cursor,
                scroll,
                party_member,
                money,
                note: note.map(|n| Cow::Owned(n.into_owned())),
            },
            Self::Shop {
                view_disc,
                cursor,
                money,
                note,
            } => SystemGuiKey::Shop {
                view_disc,
                cursor,
                money,
                note: note.map(|n| Cow::Owned(n.into_owned())),
            },
            Self::Battle {
                in_menu,
                cursor,
                line,
                prompt,
                p_hp,
                p_mp,
                e_hp,
            } => SystemGuiKey::Battle {
                in_menu,
                cursor,
                line: line.map(|l| Cow::Owned(l.into_owned())),
                prompt: Cow::Owned(prompt.into_owned()),
                p_hp,
                p_mp,
                e_hp,
            },
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
struct SpriteImage {
    bounds: DirtyRegion,
    row: u32,
    col: u32,
}

struct VisualState<'a> {
    camera: (i32, i32),
    level: u8,
    tile_anim_sig: u64,
    ambient_tint: Option<Rgba>,
    player: SpriteImage,
    marker: Option<(DirtyRegion, Rgba)>,
    overlay: Overlay<'a>,
}

impl VisualState<'_> {
    fn owned(self) -> VisualState<'static> {
        VisualState {
            camera: self.camera,
            level: self.level,
            tile_anim_sig: self.tile_anim_sig,
            ambient_tint: self.ambient_tint,
            player: self.player,
            marker: self.marker,
            overlay: self.overlay.owned(),
        }
    }

    fn cursor_change(&self, old: &Self) -> Option<usize> {
        if self.camera != old.camera
            || self.level != old.level
            || self.tile_anim_sig != old.tile_anim_sig
            || self.ambient_tint != old.ambient_tint
            || self.player != old.player
            || self.marker != old.marker
        {
            return None;
        }
        match (&self.overlay, &old.overlay) {
            (Overlay::RootMenu(new), Overlay::RootMenu(old)) if new != old => Some(*new),
            (Overlay::Panel(p, new), Overlay::Panel(q, old)) if p == q && new != old => Some(*new),
            _ => None,
        }
    }

    // Compare world-space actors after translating the retained pixels to the new camera.
    fn actors(&self, old: &Self, dx: i32, dy: i32) -> [DirtyRegion; 2] {
        let translate = |mut r: DirtyRegion| {
            r.x += dx;
            r.y += dy;
            r
        };
        let mut player = old.player;
        player.bounds = translate(player.bounds);
        let player = if self.player == player {
            DirtyRegion::empty()
        } else {
            self.player.bounds.union(&player.bounds)
        };
        let marker = old.marker.map(|(r, color)| (translate(r), color));
        let mut changed = DirtyRegion::empty();
        if self.marker != marker {
            for (r, _) in [self.marker, marker].into_iter().flatten() {
                changed = changed.union(&r);
            }
        }
        [player, changed]
    }

    fn damage(&self, old: &Self, touch_ui: bool, screen_w: u32, screen_h: u32) -> DirtyRegion {
        if self.camera != old.camera
            || self.level != old.level
            || self.tile_anim_sig != old.tile_anim_sig
            || self.ambient_tint != old.ambient_tint
        {
            return DirtyRegion::full(screen_w, screen_h);
        }
        // Idle maps and menus need no damage calculation or clipping.
        let overlay_changed = self.overlay != old.overlay;
        if !overlay_changed && self.player == old.player && self.marker == old.marker {
            return DirtyRegion::empty();
        }
        let [player, marker] = self.actors(old, 0, 0);
        let mut area = player.union(&marker);
        if overlay_changed {
            area = area
                .union(&self.overlay.bounds(touch_ui, screen_w, screen_h))
                .union(&old.overlay.bounds(touch_ui, screen_w, screen_h));
        }
        area.clipped(screen_w, screen_h)
    }
}

impl RunnerGame {
    fn visual_state(&self) -> Option<VisualState<'_>> {
        if self.transition.is_some()
            || self.flash > 0
            || self.has_dynamic_overworld_fx()
            || !self.mounted_ui.is_empty()
            || self.overworld_weather.is_some()
        {
            return None;
        }
        let overlay = if let Some(slot) = self.active_system_gui_slot() {
            let rev = self.project.system_ui().revision();
            let key = match &self.mode {
                Mode::Text(s) => SystemGuiKey::Dialog(
                    Cow::Borrowed(s.pages.front().map(String::as_str).unwrap_or("")),
                    s.portrait.as_deref().map(Cow::Borrowed),
                ),
                Mode::Whiteout(s) if s.blackout > 0 => return None,
                Mode::Whiteout(s) => SystemGuiKey::Dialog(
                    Cow::Borrowed(s.pages.front().map(String::as_str).unwrap_or("")),
                    None,
                ),
                Mode::Choice(s) => SystemGuiKey::Choice(
                    Cow::Borrowed(&s.context_text),
                    Cow::Borrowed(&s.options),
                    s.cursor,
                ),
                Mode::Menu(s) => {
                    let (view_disc, note) = match &s.view {
                        menu::MenuView::Root => (0, None),
                        menu::MenuView::Party => (1, None),
                        menu::MenuView::Bag => (2, None),
                        menu::MenuView::BagTarget { .. } => (3, None),
                        menu::MenuView::SaveSlots {
                            mode: menu::SaveSlotMode::Save,
                        } => (4, None),
                        menu::MenuView::SaveSlots {
                            mode: menu::SaveSlotMode::Load,
                        } => (5, None),
                        menu::MenuView::ConfirmOverwriteSave { .. } => (6, None),
                        menu::MenuView::Equip { .. } => (7, None),
                        menu::MenuView::Note { text, .. } => {
                            (8, Some(Cow::Borrowed(text.as_str())))
                        }
                    };
                    SystemGuiKey::Menu {
                        view_disc,
                        cursor: s.cursor,
                        scroll: s.scroll,
                        party_member: s.party_member,
                        money: self.money,
                        note,
                    }
                }
                Mode::Shop(s) => {
                    let view_disc = match s.view {
                        menu::ShopView::Root => 0,
                        menu::ShopView::Buy => 1,
                        menu::ShopView::Sell => 2,
                    };
                    SystemGuiKey::Shop {
                        view_disc,
                        cursor: s.cursor,
                        money: self.money,
                        note: s.note.as_deref().map(Cow::Borrowed),
                    }
                }
                Mode::Battle(s) if s.battle.is_animating() => return None,
                Mode::Battle(s) => SystemGuiKey::Battle {
                    in_menu: s.battle.in_menu(),
                    cursor: s.battle.cursor(),
                    line: s.battle.current_line().map(Cow::Borrowed),
                    prompt: Cow::Borrowed(s.battle.command_prompt()),
                    p_hp: s.battle.player().hp,
                    p_mp: s.battle.player().mp,
                    e_hp: s.battle.enemy().hp,
                },
                _ => return None,
            };
            Overlay::SystemGui(slot, rev, key)
        } else {
            match &self.mode {
                Mode::Overworld | Mode::Delay(_) => Overlay::None,
                Mode::Title(_) | Mode::Cutscene(_) | Mode::Approach(_) => return None,
                Mode::Text(s) if s.portrait.is_some() => return None,
                Mode::Text(s) => Overlay::Text(Cow::Borrowed(
                    s.pages.front().map(String::as_str).unwrap_or(""),
                )),
                Mode::Choice(s) => Overlay::Choice(
                    Cow::Borrowed(&s.context_text),
                    Cow::Borrowed(&s.options),
                    s.cursor,
                ),
                Mode::Menu(s) if matches!(s.view, menu::MenuView::Root) => {
                    Overlay::RootMenu(s.cursor)
                }
                Mode::Menu(s)
                    if matches!(s.view, menu::MenuView::Party)
                        && (s.scroll > 0 || s.party_member > 0) =>
                {
                    return None
                }
                Mode::Menu(s) => Overlay::Panel(
                    match s.view {
                        menu::MenuView::Party => Panel::Party,
                        menu::MenuView::Bag => Panel::Bag,
                        menu::MenuView::BagTarget { .. } => Panel::Target,
                        menu::MenuView::Equip { .. } => Panel::Equip,
                        menu::MenuView::SaveSlots { .. } => Panel::SaveSlots,
                        menu::MenuView::ConfirmOverwriteSave { .. } => Panel::ConfirmOverwrite,
                        menu::MenuView::Note { .. } => Panel::Note,
                        menu::MenuView::Root => unreachable!(),
                    },
                    s.cursor,
                ),
                Mode::Shop(s) => Overlay::Panel(Panel::Shop, s.cursor),
                Mode::Battle(s) if s.battle.is_animating() => return None,
                Mode::Battle(s) => Overlay::Panel(Panel::Battle, s.battle.cursor()),
                _ => return None,
            }
        };
        let camera = self.camera_pixels();
        let tile = self.map.as_ref().map_or(16, |m| m.tile_size().0 as i32);
        let (w, h, col) = self.player_sprite.as_ref().map_or((12, 14, 0), |sprite| {
            (
                sprite.frame_w,
                sprite.frame_h,
                frame_col(
                    self.actor.locomotion(),
                    self.actor.step_phase(),
                    sprite.cols,
                ),
            )
        });
        let x = self.actor.px().round() as i32 - camera.0 + (tile - w as i32) / 2;
        let y = self.actor.py().round() as i32 - camera.1 + tile - h as i32;
        let player = SpriteImage {
            bounds: DirtyRegion::new(x, y, w, h),
            row: self.actor.facing_row(),
            col,
        };
        let marker = self.navigation_marker().map(|((x, y), color)| {
            (
                DirtyRegion::new(
                    x * tile - camera.0,
                    y * tile - camera.1,
                    tile as u32,
                    tile as u32,
                ),
                color,
            )
        });
        let tile_anim_sig = if self.has_tile_animations {
            let elapsed_ms = self.frame_count * 1000 / 60;
            self.map
                .as_ref()
                .map_or(0, |m| m.animation_signature(elapsed_ms))
        } else {
            0
        };
        Some(VisualState {
            camera,
            level: self.actor.elevation(),
            tile_anim_sig,
            ambient_tint: self.ambient_tint,
            player,
            marker,
            overlay,
        })
    }

    /// Update the same unmodified framebuffer across draws and return its changed bounds.
    /// Call [`Self::draw`] when replacing or modifying the output surface.
    /// Scrolling reuses the overlapping pixels but still changes the complete display.
    pub fn draw_retained(&mut self, fb: &mut FrameBuffer) -> DirtyRegion {
        let full = DirtyRegion::full(fb.width, fb.height);
        let target = fb.data.as_ptr() as usize;
        let next = self
            .visual_state()
            .filter(|_| (fb.width, fb.height) == (self.screen_w, self.screen_h));
        let Some(next) = next else {
            self.retained.invalidate();
            self.draw_full(fb);
            return full;
        };
        let old = self
            .retained
            .previous
            .as_ref()
            .filter(|_| self.retained.target == target);
        let damage = old.map_or(full, |old| {
            next.damage(old, self.touch_ui, self.screen_w, self.screen_h)
        });
        if !damage.present {
            fb.clear_dirty();
            return damage;
        }
        let cursor = old.and_then(|old| next.cursor_change(old));
        let scroll = old.and_then(|old| {
            let (dx, dy) = (old.camera.0 - next.camera.0, old.camera.1 - next.camera.1);
            ((dx != 0 || dy != 0)
                && dx.unsigned_abs() < fb.width
                && dy.unsigned_abs() < fb.height
                && old.level == next.level
                && old.tile_anim_sig == next.tile_anim_sig
                && old.ambient_tint == next.ambient_tint
                && matches!(
                    (&old.overlay, &next.overlay),
                    (Overlay::None, Overlay::None)
                )
                && self
                    .map
                    .as_ref()
                    .is_some_and(RuntimeMap::scrolls_with_camera))
            .then(|| (dx, dy, next.actors(old, dx, dy)))
        });
        let next = next.owned();
        let damage = if let (Some(row), Some(saved)) = (cursor, self.retained.cursor.as_mut()) {
            saved.move_to(fb, row)
        } else if let Some((dx, dy, actors)) = scroll {
            self.scroll_map(fb, dx, dy, actors);
            full
        } else {
            if damage == full {
                if !matches!(self.mode, Mode::Battle(_)) {
                    self.draw_map_region(fb, (0, 0));
                }
            } else {
                self.repaint_map_region(fb, damage);
            }
            self.retained.cursor = self.draw_overlay(fb, true);
            damage
        };
        self.retained.target = target;
        self.retained.previous = Some(next);
        fb.dirty_region = damage;
        damage
    }

    fn repaint_map_region(&mut self, fb: &mut FrameBuffer, area: DirtyRegion) {
        let r = area.clipped(fb.width, fb.height);
        if !r.present {
            return;
        }
        let mut patch = self.retained.scratch.take().unwrap_or_else(|| {
            FrameBuffer::new(
                dotzuki_engine::render_config::RenderConfig::new(r.width, r.height),
                Rgba::BLACK,
            )
        });
        patch.width = r.width;
        patch.height = r.height;
        let stride = r.width as usize * 4;
        patch.data.resize(stride * r.height as usize, 0);
        self.draw_map_region(&mut patch, (r.x, r.y));
        for (y, row) in patch.data.chunks_exact(stride).enumerate() {
            fb.blit_row(r.x as u32, r.y as u32 + y as u32, row, r.width);
        }
        self.retained.scratch = Some(patch);
    }

    fn scroll_map(&mut self, fb: &mut FrameBuffer, dx: i32, dy: i32, actors: [DirtyRegion; 2]) {
        // One overlapping move shifts every surviving row. Wrapped pixels lie
        // in the newly exposed strips and are replaced below.
        let offset = (dy * fb.width as i32 + dx) * 4;
        let count = fb.data.len() - offset.unsigned_abs() as usize;
        let src = (-offset).max(0) as usize;
        fb.data
            .copy_within(src..src + count, offset.max(0) as usize);
        let w = dx.unsigned_abs();
        let h = dy.unsigned_abs();
        let x = if dx < 0 { (fb.width - w) as i32 } else { 0 };
        let y = if dy < 0 { (fb.height - h) as i32 } else { 0 };
        self.repaint_map_region(fb, DirtyRegion::new(0, y, fb.width, h));
        self.repaint_map_region(fb, DirtyRegion::new(x, dy.max(0), w, fb.height - h));
        for area in actors {
            self.repaint_map_region(fb, area);
        }
    }
}
