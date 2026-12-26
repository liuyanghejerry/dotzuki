//! Parsed data-table definitions shared by battles, menus and shops.
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use anyhow::{Context, Result};
use serde_json::Value;

use crate::vfs::{join_path, FileRevision, ProjectFiles};

fn normalize_record_dir(dir: &str) -> String {
    join_path(dir, "")
}

fn record_file_path(norm_dir: &str, id: &str) -> String {
    join_path(norm_dir, &format!("{id}.json"))
}

pub(crate) struct Records {
    files: Arc<dyn ProjectFiles>,
    entries: RefCell<HashMap<String, Record>>,
    directories: RefCell<HashMap<String, Directory>>,
}

struct Record {
    value: Rc<Value>,
    revision: Option<FileRevision>,
    // Mutable third-party VFSes without revision tokens still see exact edits.
    bytes: Option<Vec<u8>>,
}

struct Directory {
    ids: Rc<[String]>,
    revision: Option<FileRevision>,
}

impl Records {
    pub(crate) fn new(files: Arc<dyn ProjectFiles>) -> Self {
        Self {
            files,
            entries: RefCell::default(),
            directories: RefCell::default(),
        }
    }

    pub(crate) fn invalidate(&self, dir: &str, path: &str) {
        let norm_dir = normalize_record_dir(dir);
        let norm_path = join_path(path, "");
        self.directories.borrow_mut().remove(&norm_dir);
        self.entries.borrow_mut().remove(&norm_path);
    }

    pub(crate) fn ids(&self, dir: &str) -> Rc<[String]> {
        let norm_dir = normalize_record_dir(dir);
        let revision = self.files.revision(&norm_dir);
        let cacheable = self.files.is_immutable() || revision.is_some();
        let mut directories = self.directories.borrow_mut();
        if let Some(entry) = directories.get(&norm_dir) {
            if cacheable && entry.revision == revision {
                return Rc::clone(&entry.ids);
            }
        }
        let mut ids: Vec<_> = self
            .files
            .list(&norm_dir)
            .into_iter()
            .filter_map(|path| {
                let rel = if norm_dir.is_empty() {
                    path.as_str()
                } else {
                    path.strip_prefix(&norm_dir)?.strip_prefix('/')?
                };
                let name = rel.strip_suffix(".json")?;
                (!name.is_empty() && !name.contains('/') && !name.starts_with('.'))
                    .then(|| name.to_owned())
            })
            .collect();
        ids.sort();
        ids.dedup();
        let ids: Rc<[String]> = ids.into();
        if cacheable {
            directories.insert(
                norm_dir,
                Directory {
                    ids: Rc::clone(&ids),
                    revision,
                },
            );
        }
        ids
    }

    pub(crate) fn contains(&self, dir: &str, id: &str) -> bool {
        let norm_dir = normalize_record_dir(dir);
        if self.files.is_immutable() && !id.contains('/') {
            return self
                .ids(&norm_dir)
                .binary_search_by(|key| key.as_str().cmp(id))
                .is_ok();
        }
        self.files.exists(&record_file_path(&norm_dir, id))
    }

    pub(crate) fn read(&self, dir: &str, id: &str) -> Result<Rc<Value>> {
        let norm_dir = normalize_record_dir(dir);
        let path = record_file_path(&norm_dir, id);
        let revision = self.files.revision(&path);
        let check_bytes = !self.files.is_immutable() && revision.is_none();
        let mut entries = self.entries.borrow_mut();
        let cached = entries.get(&path);
        if let Some(entry) = cached {
            if !check_bytes && entry.revision == revision {
                return Ok(Rc::clone(&entry.value));
            }
        }
        let bytes = self
            .files
            .read_bytes(&path)
            .with_context(|| format!("failed to read {path}"))?;
        if let Some(entry) = cached {
            if check_bytes && entry.bytes.as_deref() == Some(bytes.as_ref()) {
                return Ok(Rc::clone(&entry.value));
            }
        }
        let value = Rc::new(
            serde_json::from_slice(&bytes).with_context(|| format!("failed to parse {path}"))?,
        );
        entries.insert(
            path,
            Record {
                value: Rc::clone(&value),
                revision,
                bytes: check_bytes.then(|| bytes.into_owned()),
            },
        );
        Ok(value)
    }
}
