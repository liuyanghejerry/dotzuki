//! Optional host services. Games can run unchanged on a host with no services.
//! Requests are explicit, bounded and never wait for a platform callback.
use crate::interaction::{Pointer, Source};
use alloc::collections::VecDeque;
use alloc::string::String;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Capabilities {
    pub haptics: bool,
    pub orientation: bool,
    pub text_input: bool,
    pub back: bool,
    pub audio_focus: bool,
    pub keyboard: bool,
    pub mouse: bool,
    pub gamepad: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Orientation {
    Auto,
    Portrait,
    Landscape,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Request {
    Haptic { ms: u16 },
    Orientation { value: Orientation },
    TextInput { initial: String, limit: u16 },
    DismissKeyboard,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    Viewport {
        value: crate::viewport::Viewport,
    },
    Capabilities {
        value: Capabilities,
    },
    Buttons {
        source: Source,
        id: u32,
        mask: u16,
    },
    Pointer {
        #[serde(flatten)]
        point: Pointer,
    },
    Clock {
        ms: u64,
    },
    Back,
    Focus {
        active: bool,
    },
    AudioFocus {
        active: bool,
    },
    /// Committed UTF-8 only. Hosts own IME composition. None means cancelled.
    Text {
        value: Option<String>,
    },
    Cancel,
    /// Unmount a transient host, for example when leaving the editor preview.
    Detach,
}

#[derive(Debug)]
pub struct Device {
    pub capabilities: Capabilities,
    active: bool,
    audio: bool,
    queue: VecDeque<Request>,
    editing: Option<u16>,
}

impl Default for Device {
    fn default() -> Self {
        Self {
            capabilities: Capabilities::default(),
            active: true,
            audio: true,
            queue: VecDeque::new(),
            editing: None,
        }
    }
}

impl Device {
    pub fn active(&self) -> bool {
        self.active
    }
    pub fn audible(&self) -> bool {
        self.active && self.audio
    }
    pub fn editing(&self) -> bool {
        self.editing.is_some()
    }

    pub fn request(&mut self, request: Request) -> bool {
        if !self.active {
            return false;
        }
        if matches!(request, Request::DismissKeyboard) && self.editing() {
            self.queue
                .retain(|r| !matches!(r, Request::TextInput { .. }));
            if self.queue.len() >= 32 {
                self.queue.pop_back();
            }
        }
        if self.queue.len() >= 32 {
            return false;
        }
        let supported = match &request {
            Request::Haptic { ms } => self.capabilities.haptics && (1..=500).contains(ms),
            Request::Orientation { .. } => self.capabilities.orientation,
            Request::TextInput { initial, limit } => {
                if !self.capabilities.text_input
                    || self.editing()
                    || !(1..=4096).contains(limit)
                    || initial.chars().count() > *limit as usize
                {
                    return false;
                }
                self.editing = Some(*limit);
                true
            }
            Request::DismissKeyboard => self.editing.take().is_some(),
        };
        if supported {
            self.queue.push_back(request);
        }
        supported
    }

    pub fn next_request(&mut self) -> Option<Request> {
        self.queue.pop_front()
    }

    /// Apply lifecycle notifications, even on a host where the game is paused.
    pub fn notify(&mut self, event: &Event) {
        match event {
            Event::Detach => *self = Self::default(),
            Event::Capabilities { value } => {
                self.capabilities = *value;
                if !value.text_input {
                    self.editing = None;
                    self.queue
                        .retain(|r| !matches!(r, Request::TextInput { .. }));
                }
            }
            Event::Focus { active } => {
                self.active = *active;
                if !self.active {
                    self.queue.clear();
                    self.editing = None;
                }
            }
            Event::AudioFocus { active } => self.audio = *active,
            _ => {}
        }
    }

    /// Ignore stale or unsolicited text. A cancelled edit is distinct from
    /// committing an empty string. Limits count Unicode scalar values.
    pub fn commit_text(&mut self, value: Option<String>) -> Option<Option<String>> {
        let n = self.editing.take()?;
        Some(value.map(|s| s.chars().take(n as usize).collect()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unavailable_services_and_focus_loss_do_not_stall_a_game() {
        let mut d = Device::default();
        let text = Request::TextInput {
            initial: String::new(),
            limit: 2,
        };
        assert!(!d.request(text.clone()));
        assert!(!d.request(Request::Haptic { ms: 20 }));
        d.notify(&Event::Capabilities {
            value: Capabilities {
                text_input: true,
                ..Default::default()
            },
        });
        assert!(d.request(text.clone()));
        assert!(!d.request(text.clone()));
        assert_eq!(d.next_request(), Some(text.clone()));
        assert_eq!(
            d.commit_text(Some("你好abc".into())),
            Some(Some("你好".into()))
        );
        assert!(d.request(text));
        d.notify(&Event::AudioFocus { active: false });
        assert!(d.active() && !d.audible());
        d.notify(&Event::Focus { active: false });
        assert!(!d.editing() && d.next_request().is_none());
        assert_eq!(d.commit_text(Some("stale".into())), None);
        d.notify(&Event::Focus { active: true });
        assert!(!d.audible());
    }
}
