use std::{collections::HashMap, rc::Rc};

/// Scene-local flag writes over a shared snapshot of a game's persistent flags.
#[derive(Default)]
pub struct SceneFlags {
    base: Option<Rc<HashMap<String, bool>>>,
    changes: HashMap<String, bool>,
}

impl SceneFlags {
    pub fn from_snapshot(base: Rc<HashMap<String, bool>>) -> Self {
        Self {
            base: Some(base),
            changes: HashMap::new(),
        }
    }

    pub fn get(&self, flag: &str) -> bool {
        self.changes
            .get(flag)
            .or_else(|| self.base.as_ref()?.get(flag))
            .copied()
            .unwrap_or(false)
    }

    pub fn set(&mut self, flag: String, value: bool) {
        if self.base.as_ref().and_then(|base| base.get(&flag)) == Some(&value) {
            self.changes.remove(&flag);
        } else {
            self.changes.insert(flag, value);
        }
    }

    /// Non-mutating view of pending flag changes accumulated during this scene.
    pub fn changes(&self) -> &HashMap<String, bool> {
        &self.changes
    }

    /// Includes an explicitly reset flag even when it was absent at scene start.
    pub fn into_changes(self) -> HashMap<String, bool> {
        self.changes
    }

    #[cfg(feature = "script-boa")]
    pub(crate) fn release_snapshot(&mut self) {
        self.base = None;
    }

    #[cfg(feature = "script-boa")]
    pub(crate) fn snapshot(&self) -> HashMap<String, bool> {
        let mut flags = self.base.as_deref().cloned().unwrap_or_default();
        flags.extend(self.changes.clone());
        flags
    }
}
