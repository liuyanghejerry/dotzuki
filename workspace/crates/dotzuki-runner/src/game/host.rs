//! Optional window services shared by Wasm, native shells and embedders.
use super::*;
use dotzuki_engine::{
    device::{Device, Event, Orientation, Request},
    interaction::{Buttons, Gesture, Gestures, Kind, Target},
    viewport::{fit, to_surface, Viewport},
};
use dotzuki_renderer::responsive::{typography::Fonts, DisplayList, Document};

/// Dynamic values exposed by ui_context. Mounted-screen data and geometry
/// explicitly invalidate the cache; an idle HUD should allocate nothing.
struct Bindings {
    flags: Rc<HashMap<String, bool>>,
    vars: HashMap<String, SaveVar>,
    money: u32,
    lang: String,
}

#[derive(Default)]
pub(super) struct Host {
    bindings: Option<Bindings>,
    pub device: Device,
    pub viewport: Option<Viewport>,
    buttons: Buttons,
    pulse: u16,
    suppressed: u16,
    contacts: Gestures,
    events: VecDeque<Gesture>,
    list: DisplayList,
    revision: u32,
    variable: Option<String>,
    pub(super) text_committed: bool,
    fonts: Option<Fonts>,
}
impl Host {
    pub fn cancel_contacts(&mut self) {
        if let Some(g) = self.contacts.reset() {
            self.record(g);
        }
        self.pulse = 0;
    }
    fn record(&mut self, g: Gesture) {
        if self.events.len() == 128 {
            self.events.pop_front();
        }
        self.events.push_back(g);
    }
    pub fn modal(&self) -> bool {
        self.list.widgets.iter().any(|w| w.modal)
    }
    /// Even without new button events a modal or a key held across its
    /// dismissal can require filtering the caller's input.
    pub fn needs_input_merge(&self) -> bool {
        !self.buttons.is_idle()
            || self.pulse != 0
            || self.suppressed != 0
            || !self.list.widgets.is_empty()
    }
    pub fn input(&mut self, legacy: &InputState) -> InputState {
        let f = self.buttons.frame();
        let pulse = core::mem::take(&mut self.pulse);
        let held = legacy.raw_current() | f.held;
        let previous = legacy.raw_previous() | f.previous;
        let edges = (legacy.pressed_mask() & !f.previous) | (f.pressed & !legacy.raw_previous());
        // A held direction that closed a modal must not start a walk below it.
        let prior = self.suppressed;
        self.suppressed &= held;
        if self.modal() {
            self.suppressed = held;
            return InputState::from_explicit_channels(0, 0, pulse);
        }
        InputState::from_explicit_channels(
            held & !self.suppressed,
            previous & !prior,
            (edges & !self.suppressed) | pulse,
        )
    }
}

impl RunnerGame {
    pub(super) fn invalidate_overlay(&mut self) {
        self.host.cancel_contacts();
        self.host.bindings = None;
        self.host.revision = self.host.revision.wrapping_add(1).max(1);
        self.refresh_overlay();
    }

    pub(super) fn refresh_overlay(&mut self) {
        let Some(v) = self.host.viewport else { return };
        if self.host.bindings.as_ref().is_some_and(|b| {
            Rc::ptr_eq(&b.flags, &self.flags)
                && b.money == self.money
                && b.lang == self.lang
                && b.vars == self.vars
        }) {
            return;
        }
        let mut list = DisplayList::default();
        for screen in &self.mounted_ui {
            if !screen.responsive.roots.is_empty() {
                list.append(&screen.responsive, v, &self.ui_context(&screen.data));
            }
        }
        self.host.bindings = (!list.widgets.is_empty()
            || self
                .mounted_ui
                .iter()
                .any(|ui| !ui.responsive.roots.is_empty()))
        .then(|| Bindings {
            flags: self.flags.clone(),
            vars: self.vars.clone(),
            money: self.money,
            lang: self.lang.clone(),
        });
        if self.host.list != list {
            self.host.cancel_contacts();
            self.host.list = list;
            self.host.revision = self.host.revision.wrapping_add(1).max(1);
            if self.host.modal() {
                self.cancel_navigation();
            }
        }
    }

    /// Build a display list without activating the screen or changing game state.
    pub fn preview_ui(&self, name: &str, v: Viewport) -> Option<DisplayList> {
        if !v.valid() {
            return None;
        }
        let doc: Document = serde_json::from_str(self.project.ui_layout_json(name)?).ok()?;
        let mut list = DisplayList::default();
        list.append(&doc, v, &self.ui_context(&Default::default()));
        Some(list)
    }

    pub fn responsive_screens(&self) -> Vec<String> {
        self.project
            .report()
            .ui_layouts
            .iter()
            .filter_map(|(name, json, _)| {
                let doc: Document = serde_json::from_str(json).ok()?;
                (!doc.roots.is_empty()).then(|| name.clone())
            })
            .collect()
    }

    pub fn overlay(&self, after: u32) -> Option<(u32, &DisplayList)> {
        let h = &self.host;
        (h.viewport.is_some() && after != h.revision).then_some((h.revision, &h.list))
    }

    /// A lossless display list for native text, inspection and hit testing.
    pub fn overlay_json(&self, after: u32) -> Option<String> {
        self.overlay(after).map(|(revision, list)| {
            serde_json::json!({
                "revision":revision,"widgets":list.widgets,"issues":list.issues,
            })
            .to_string()
        })
    }

    /// Optional transparent RGBA texture. Prefer native text if no project
    /// fonts are supplied. The embedded pixel face remains available offline.
    pub fn render_overlay(&mut self) -> Option<FrameBuffer> {
        let v = self.host.viewport?;
        if self.host.list.widgets.is_empty() {
            return None;
        }
        self.load_fonts();
        self.host.fonts.as_ref()?.render(&self.host.list, v)
    }
    pub fn render_preview(&mut self, name: &str, v: Viewport) -> Option<FrameBuffer> {
        let list = self.preview_ui(name, v)?;
        self.load_fonts();
        self.host.fonts.as_ref()?.render(&list, v)
    }
    fn load_fonts(&mut self) {
        self.host.fonts.get_or_insert_with(|| {
            let mut fonts = Fonts::default();
            let files = self.project.files();
            let mut paths = files.list("assets/fonts");
            paths.sort();
            for path in paths {
                if let Some((name, "ttf" | "otf")) = path.rsplit_once('.') {
                    if let Ok(bytes) = files.read(&path) {
                        fonts.register(name.rsplit('/').next().unwrap_or(name).to_string(), bytes);
                    }
                }
            }
            fonts
        });
    }

    pub fn next_gesture(&mut self) -> Option<Gesture> {
        self.host.events.pop_front()
    }
    pub fn next_request(&mut self) -> Option<Request> {
        self.host.device.next_request()
    }
    pub fn device(&self) -> &Device {
        &self.host.device
    }

    /// Request a platform service. Missing services fail synchronously.
    pub fn request_device(&mut self, action: &str) -> bool {
        let request = match action.split_once(':') {
            Some(("haptic", s)) => Request::Haptic {
                ms: s.parse().unwrap_or(0),
            },
            Some(("orientation", s)) => Request::Orientation {
                value: match s {
                    "auto" => Orientation::Auto,
                    "landscape" => Orientation::Landscape,
                    "portrait" => Orientation::Portrait,
                    _ => return false,
                },
            },
            Some(("text", key)) if !key.is_empty() => {
                let initial = match self.var(key) {
                    Some(SaveVar::Text(s)) => s.clone(),
                    _ => String::new(),
                };
                if !self.host.device.request(Request::TextInput {
                    initial,
                    limit: 256,
                }) {
                    return false;
                }
                self.host.text_committed = false;
                self.host.variable = Some(key.to_owned());
                self.cancel_pointer_input();
                self.host.buttons.clear();
                return true;
            }
            _ => return false,
        };
        self.host.device.request(request)
    }

    fn dispatch_gesture(&mut self, g: Gesture) -> bool {
        self.host.record(g);
        match g.target {
            Target::Blocked => false,
            Target::World => {
                if g.kind != Kind::Tap {
                    return true;
                }
                let Some(v) = self.host.viewport else {
                    return false;
                };
                let (w, h) = (self.screen_w as f32, self.screen_h as f32);
                to_surface(fit(v.scene, w, h), g.x, g.y, w, h).is_some_and(|(x, y)| self.tap(x, y))
            }
            Target::Ui(i) => {
                let Some(widget) = self.host.list.widgets.get(i as usize) else {
                    return false;
                };
                let action = widget.actions.binding(g.kind).to_owned();
                if matches!(
                    g.kind,
                    Kind::DragStart | Kind::Drag | Kind::PinchStart | Kind::Pinch | Kind::Cancel
                ) {
                    // Continuous gestures remain observable without repeatedly
                    // activating a command while fingers are still down.
                    return true;
                }
                let bit = match action.as_str() {
                    "a" => 1,
                    "b" => 2,
                    "select" => 4,
                    "start" => 8,
                    "right" => 16,
                    "left" => 32,
                    "up" => 64,
                    "down" => 128,
                    "r" => 256,
                    "l" => 512,
                    _ => 0,
                };
                if bit != 0 {
                    self.host.pulse |= bit;
                } else if let Some(name) = action.strip_prefix("story:") {
                    if matches!(self.mode, Mode::Overworld | Mode::Idle)
                        && self.transition.is_none()
                    {
                        if let Some(scene) = self
                            .scene_with_storyline(self.current_map_id().unwrap_or_default(), name)
                        {
                            self.cancel_navigation();
                            self.activate(&scene, name);
                            self.refresh_panel(true);
                        }
                    }
                } else {
                    self.request_device(&action);
                }
                true
            }
        }
    }

    /// Returns true for consumed input, including a modal's empty background.
    /// Use the same monotonic clock for pointer samples and clock events.
    pub fn host_event(&mut self, event: Event) -> bool {
        self.host.device.notify(&event);
        match event {
            Event::Viewport { value } => {
                if !value.valid() {
                    return false;
                }
                if self.host.viewport != Some(value) {
                    self.cancel_pointer_input();
                    self.host.viewport = Some(value);
                    self.invalidate_overlay();
                }
            }
            Event::Detach => {
                self.set_touch_ui(false);
                self.cancel_pointer_input();
                self.host = Host::default();
            }
            Event::Capabilities { value } => {
                if !value.text_input {
                    self.host.variable = None;
                }
            }
            Event::AudioFocus { .. } => {}
            Event::Cancel | Event::Focus { .. } => {
                self.cancel_pointer_input();
                self.host.buttons.clear();
                self.host.suppressed = 0;
                if !self.host.device.active() {
                    self.host.variable = None;
                }
            }
            Event::Text { value } => {
                let Some(text) = self.host.device.commit_text(value) else {
                    return false;
                };
                if let (Some(key), Some(s)) = (self.host.variable.take(), text) {
                    self.host.text_committed = true;
                    self.set_var(key, SaveVar::Text(s));
                    self.refresh_overlay();
                }
            }
            _ if !self.host.device.active() => return false,
            Event::Back => {
                if self.host.device.editing() {
                    self.host.variable = None;
                    return self.host.device.request(Request::DismissKeyboard);
                }
                if self.host.modal() {
                    return true;
                }
                if !matches!(self.mode, Mode::Menu(_) | Mode::Shop(_))
                    && !matches!(&self.mode, Mode::Battle(s) if s.battle.can_go_back())
                    && !matches!(&self.mode, Mode::Title(s) if s.view != super::title::TitleSubView::Root)
                {
                    return false;
                }
                self.host.pulse |= GbButton::B.bit_mask();
            }
            _ if self.host.device.editing() => return true,
            Event::Buttons { source, id, mask } => self.host.buttons.set(source, id, mask),
            Event::Clock { ms } => {
                if let Some(g) = self.host.contacts.poll(ms) {
                    self.dispatch_gesture(g);
                }
            }
            Event::Pointer { point } => {
                let Some(v) = self.host.viewport else {
                    return false;
                };
                let mut hit = self.host.list.hit(v, point.x, point.y);
                if hit == Target::World {
                    let scene = fit(v.scene, self.screen_w as f32, self.screen_h as f32);
                    if !dotzuki_engine::viewport::contains(scene, point.x, point.y)
                        || (self.panel.is_some() && !self.can_open_menu())
                    {
                        hit = Target::Blocked;
                    }
                }
                for g in self.host.contacts.feed(point, hit) {
                    self.dispatch_gesture(g);
                }
                return hit != Target::Blocked || self.host.modal();
            }
        }
        true
    }
}
