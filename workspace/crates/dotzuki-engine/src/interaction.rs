//! Platform-neutral, timestamped input in logical window units.
//! Resolve the topmost target on *every* sample. A pointer never falls through
//! a UI layer, even when it leaves that layer or a different screen is mounted.
use alloc::vec::Vec;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Touch,
    Mouse,
    Keyboard,
    Gamepad,
}

/// A hit test resolves to exactly one owner. Use Blocked for modal backdrops,
/// unsafe areas, or an occluded part of the window. Change the UI id when
/// replacing a target, even if the new widget has the same bounds.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Target {
    Blocked,
    Ui(u64),
    World,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Down,
    Move,
    Up,
    Cancel,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Pointer {
    pub source: Source,
    pub id: u32,
    pub phase: Phase,
    pub x: f32,
    pub y: f32,
    pub ms: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Tap,
    LongPress,
    DragStart,
    Drag,
    DragEnd,
    Swipe,
    PinchStart,
    Pinch,
    PinchEnd,
    Cancel,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Gesture {
    pub source: Source,
    pub id: u32,
    pub target: Target,
    pub kind: Kind,
    /// Position or pinch midpoint. Deltas are relative to the original down.
    pub x: f32,
    pub y: f32,
    pub dx: f32,
    pub dy: f32,
    /// Distance relative to the original pinch span, 1 for other gestures.
    pub scale: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Thresholds {
    pub slop: f32,
    pub hold_ms: u64,
    pub swipe_distance: f32,
    pub swipe_ms: u64,
}

impl Default for Thresholds {
    fn default() -> Self {
        Self {
            slop: 8.,
            hold_ms: 500,
            swipe_distance: 48.,
            swipe_ms: 350,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Contact {
    start: Pointer,
    pos: Pointer,
    target: Target,
    dragging: bool,
    held: bool,
}

impl Contact {
    fn event(self, kind: Kind) -> Gesture {
        Gesture {
            source: self.pos.source,
            id: self.pos.id,
            target: self.target,
            kind,
            x: self.pos.x,
            y: self.pos.y,
            dx: self.pos.x - self.start.x,
            dy: self.pos.y - self.start.y,
            scale: 1.,
        }
    }
}

fn span(a: Pointer, b: Pointer) -> f32 {
    libm::hypotf(a.x - b.x, a.y - b.y)
}

#[derive(Default, Debug)]
pub struct Gestures {
    pub thresholds: Thresholds,
    first: Option<Contact>,
    second: Option<Pointer>,
    pinch_span: f32,
    // Retire the entire sequence after a pinch, cancellation or third finger.
    // Remaining fingers have to lift before a new single tap can start.
    active: Vec<(Source, u32)>,
}

impl Gestures {
    fn pinch(&self, kind: Kind) -> Gesture {
        let a = self.first.unwrap();
        let b = self.second.unwrap();
        let mut event = a.event(kind);
        event.x = (a.pos.x + b.x) * 0.5;
        event.y = (a.pos.y + b.y) * 0.5;
        // At pinch start the contact origin has been reset to the midpoint.
        event.dx = event.x - a.start.x;
        event.dy = event.y - a.start.y;
        event.scale = span(a.pos, b) / self.initial_span();
        event
    }

    fn initial_span(&self) -> f32 {
        self.pinch_span.max(0.001)
    }

    fn retire(&mut self) -> Option<Gesture> {
        self.second = None;
        self.first.take().map(|c| c.event(Kind::Cancel))
    }

    /// The host lost all pointers, e.g. on blur or relayout.
    pub fn reset(&mut self) -> Option<Gesture> {
        self.active.clear();
        self.retire()
    }

    /// Poll the host's monotonic clock for an unmoving long press.
    pub fn poll(&mut self, ms: u64) -> Option<Gesture> {
        let c = self.first.as_mut()?;
        if self.second.is_none()
            && !c.dragging
            && !c.held
            && ms.saturating_sub(c.start.ms) >= self.thresholds.hold_ms
        {
            c.held = true;
            return Some(c.event(Kind::LongPress));
        }
        None
    }

    /// Host coordinates are logical pixels. A swipe is a terminal drag
    /// classification, never an additional tap or drag-end action.
    pub fn feed(&mut self, p: Pointer, hit: Target) -> Vec<Gesture> {
        let mut out = Vec::new();
        if !matches!(p.source, Source::Mouse | Source::Touch) {
            return out;
        }
        let key = (p.source, p.id);
        let valid = p.x.is_finite() && p.y.is_finite() && p.x.abs() < 1e7 && p.y.abs() < 1e7;
        if p.phase == Phase::Down {
            if self.active.contains(&key) || self.active.len() >= 16 {
                out.extend(self.retire());
                return out;
            }
            self.active.push(key);
            if !valid || hit == Target::Blocked {
                out.extend(self.retire());
                return out;
            }
            if self.active.len() == 1 {
                self.first = Some(Contact {
                    start: p,
                    pos: p,
                    target: hit,
                    dragging: false,
                    held: false,
                });
            } else if let Some(mut a) = self.first {
                if self.active.len() != 2
                    || a.target != hit
                    || a.held
                    || a.pos.source != Source::Touch
                    || p.source != Source::Touch
                    || span(a.pos, p) < 1.
                {
                    out.extend(self.retire());
                    return out;
                }
                if a.dragging {
                    out.push(a.event(Kind::Cancel));
                }
                self.pinch_span = span(a.pos, p);
                a.start.x = (a.pos.x + p.x) * 0.5;
                a.start.y = (a.pos.y + p.y) * 0.5;
                self.first = Some(a);
                self.second = Some(p);
                out.push(self.pinch(Kind::PinchStart));
            }
            return out;
        }
        if !self.active.contains(&key) {
            return out;
        }
        if matches!(p.phase, Phase::Cancel | Phase::Up) {
            self.active.retain(|k| *k != key);
        }
        let Some(mut a) = self.first else { return out };
        if !valid || hit != a.target || p.phase == Phase::Cancel || p.ms < a.start.ms {
            out.extend(self.retire());
            return out;
        }
        if self.second.is_some() {
            if a.pos.id == p.id {
                a.pos = p;
                self.first = Some(a);
            } else {
                self.second = Some(p);
            }
            if p.phase == Phase::Up {
                out.push(self.pinch(Kind::PinchEnd));
                self.retire();
            } else {
                out.push(self.pinch(Kind::Pinch));
            }
            return out;
        }
        a.pos = p;
        let distance = span(a.start, p);
        let elapsed = p.ms - a.start.ms;
        let t = self.thresholds;
        if !a.held && !a.dragging && distance > t.slop {
            a.dragging = true;
            out.push(a.event(Kind::DragStart));
        }
        if p.phase == Phase::Up {
            self.first = None;
            if a.dragging {
                out.push(
                    a.event(if distance >= t.swipe_distance && elapsed <= t.swipe_ms {
                        Kind::Swipe
                    } else {
                        Kind::DragEnd
                    }),
                );
            } else if !a.held {
                out.push(a.event(if elapsed >= t.hold_ms {
                    Kind::LongPress
                } else {
                    Kind::Tap
                }));
            }
        } else {
            if a.dragging {
                out.push(a.event(Kind::Drag));
            }
            self.first = Some(a);
            out.extend(self.poll(p.ms));
        }
        out
    }
}

/// Buttons are logical, using the existing A/B/Select/Start/directions/R/L
/// mask. Devices have independent ownership even when mapped to the same key.
#[derive(Debug, Default)]
pub struct Buttons {
    devices: Vec<((Source, u32), u16)>,
    pending: u16,
    previous: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ButtonFrame {
    pub held: u16,
    pub previous: u16,
    pub pressed: u16,
}

impl Buttons {
    fn held(&self) -> u16 {
        self.devices.iter().fold(0, |all, (_, mask)| all | mask)
    }

    /// True when the next frame has no held buttons, press edges or releases.
    #[inline]
    pub fn is_idle(&self) -> bool {
        self.devices.is_empty() && self.pending == 0 && self.previous == 0
    }

    /// Complete device state. Pass zero on disconnect.
    pub fn set(&mut self, source: Source, id: u32, mask: u16) {
        let mask = mask & 0x03ff;
        let key = (source, id);
        let before = self.held();
        if mask == 0 {
            self.devices.retain(|(k, _)| *k != key);
        } else if let Some((_, bits)) = self.devices.iter_mut().find(|(k, _)| *k == key) {
            *bits = mask;
        } else if self.devices.len() < 64 {
            self.devices.push((key, mask));
        }
        self.pending |= self.held() & !before;
    }

    /// Drain exactly once. A consumer removes its bits before forwarding the
    /// frame to the next layer so held input cannot re-trigger beneath a modal.
    pub fn frame(&mut self) -> ButtonFrame {
        let held = self.held();
        let pressed = core::mem::take(&mut self.pending);
        let previous = core::mem::replace(&mut self.previous, held);
        ButtonFrame {
            held,
            previous,
            pressed,
        }
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

impl ButtonFrame {
    pub fn consume(&mut self, mask: u16) -> Self {
        let taken = Self {
            held: self.held & mask,
            previous: self.previous & mask,
            pressed: self.pressed & mask,
        };
        self.held &= !mask;
        self.previous &= !mask;
        self.pressed &= !mask;
        taken
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Phase::*;
    fn p(id: u32, phase: Phase, x: f32, ms: u64) -> Pointer {
        Pointer {
            source: Source::Touch,
            id,
            phase,
            x,
            y: 5.,
            ms,
        }
    }
    #[test]
    fn stationary_hold_drag_swipe_and_mouse_have_distinct_terminal_events() {
        let mut g = Gestures::default();
        let w = Target::World;
        g.feed(p(1, Down, 1., 1), w);
        assert!(g.poll(500).is_none());
        assert_eq!(g.poll(501).unwrap().kind, Kind::LongPress);
        assert!(g.feed(p(1, Up, 1., 530), w).is_empty());
        g.feed(p(1, Down, 1., 600), w);
        assert_eq!(g.feed(p(1, Move, 16., 610), w)[0].kind, Kind::DragStart);
        assert_eq!(g.feed(p(1, Up, 80., 700), w)[0].kind, Kind::Swipe);
        g.feed(p(1, Down, 10., 750), w);
        assert_eq!(g.feed(p(1, Up, 80., 1400), w)[1].kind, Kind::DragEnd);
        let mut mouse = p(3, Down, 0., 1600);
        mouse.source = Source::Mouse;
        g.feed(mouse, w);
        mouse.phase = Up;
        assert_eq!(g.feed(mouse, w)[0].kind, Kind::Tap);
    }
    #[test]
    fn modal_replacement_or_crossing_a_hinge_never_rearms_contact() {
        let mut g = Gestures::default();
        for next in [Target::Blocked, Target::World, Target::Ui(2)] {
            g.feed(p(1, Down, 10., 1), Target::Ui(1));
            assert_eq!(g.feed(p(1, Move, 11., 2), next)[0].kind, Kind::Cancel);
            assert!(g.feed(p(1, Up, 10., 3), Target::Ui(1)).is_empty());
        }
    }
    #[test]
    fn pinch_owns_both_fingers_and_cancels_drag() {
        let mut g = Gestures::default();
        let w = Target::World;
        g.feed(p(1, Down, 0., 0), w);
        g.feed(p(1, Move, 10., 100), w);
        let v = g.feed(p(2, Down, 20., 101), w);
        assert_eq!((v[0].kind, v[1].kind), (Kind::Cancel, Kind::PinchStart));
        assert_eq!(g.feed(p(2, Move, 30., 110), w)[0].scale, 2.);
        assert_eq!(g.feed(p(1, Up, 10., 111), w)[0].kind, Kind::PinchEnd);
        assert!(g.feed(p(2, Up, 30., 112), w).is_empty());
    }
    #[test]
    fn buttons_stay_active_until_taps_and_releases_are_drained() {
        let mut b = Buttons::default();
        assert!(b.is_idle());
        b.set(Source::Touch, 0, 1);
        b.set(Source::Touch, 0, 0);
        assert!(!b.is_idle());
        assert_eq!(b.frame().pressed, 1);
        assert!(b.is_idle());

        b.set(Source::Keyboard, 0, 2);
        assert_eq!(b.frame().held, 2);
        assert!(!b.is_idle());
        b.set(Source::Keyboard, 0, 0);
        assert!(!b.is_idle());
        assert_eq!(b.frame().previous, 2);
        assert!(b.is_idle());
    }
    #[test]
    fn one_device_cannot_release_another_or_replay_consumed_buttons() {
        let mut b = Buttons::default();
        b.set(Source::Keyboard, 0, 1);
        b.set(Source::Gamepad, 2, 1);
        b.set(Source::Touch, 3, 2);
        b.set(Source::Touch, 3, 0);
        let mut f = b.frame();
        assert_eq!(f.consume(1).pressed, 1);
        assert_eq!((f.held, f.pressed), (0, 2));
        b.set(Source::Keyboard, 0, 0);
        assert_eq!(
            b.frame(),
            ButtonFrame {
                held: 1,
                previous: 1,
                pressed: 0
            }
        );
        b.clear();
        assert_eq!(b.frame().held, 0);
    }
}
