//! Disk-backed scene providers: compile `.scene` files from a directory
//! tree at runtime, with mtime-based hot reload.
//!
//! This is the runtime counterpart of the build-time embedded path in
//! [`crate::loader`]: instead of `include!`-ing pre-compiled artifacts it
//! compiles `.scene` sources on the fly, so a game can point the engine at a
//! scripts directory (e.g. a `--scripts-dir` CLI flag) and iterate on scenes
//! without rebuilding.
//!
//! Directory layout contract (the root directory itself is injected by the
//! caller):
//!
//! - `<dir>/<scene-id>/script.scene` — one scene per subdirectory; the scene
//!   id is the subdirectory name.
//! - `<dir>/shared/<name>.scene` — shared modules, registered under the
//!   scene id `shared/<name>` (AST provider only).

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::ast::GameScene;
use crate::compiler::{
    compile_scene_to_ast_with_disk_cache, compile_scene_to_js_with_disk_cache, content_hash,
    DiskDependencyMeta, DiskImportCache,
};

/// Filesystem metadata tracked for one loaded scene file (and any transitive
/// `@import` dependencies embedded into it), used by `check_reload` to detect
/// on-disk changes — including backward timestamp jumps (restored backups or
/// `cp -p`) and same-timestamp content replacements.
pub struct SceneFileMeta {
    pub path: PathBuf,
    pub modified: SystemTime,
    pub dependencies: Vec<(PathBuf, SystemTime)>,
    content_hash: u64,
    dependency_hashes: Vec<u64>,
}

/// A scene file discovered on disk: its scene id, path, and mtime.
struct SceneFile {
    id: String,
    path: PathBuf,
    modified: SystemTime,
}

fn modified_or_epoch(path: &Path) -> SystemTime {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .unwrap_or(SystemTime::UNIX_EPOCH)
}

/// Collect `<dir>/shared/<name>.scene` files; scene id is `shared/<name>`.
fn collect_shared_files(dir: &Path) -> Result<Vec<SceneFile>, String> {
    let mut files = Vec::new();
    let shared_dir = dir.join("shared");
    if !shared_dir.is_dir() {
        return Ok(files);
    }
    let entries = fs::read_dir(&shared_dir).map_err(|e| format!("read_dir: {}", e))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("dir entry: {}", e))?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        if path.extension().and_then(|e| e.to_str()) != Some("scene") {
            continue;
        }
        let name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
        if name.is_empty() {
            continue;
        }
        files.push(SceneFile {
            id: format!("shared/{}", name),
            modified: modified_or_epoch(&path),
            path,
        });
    }
    Ok(files)
}

/// Collect `<dir>/<scene-id>/script.scene` files; scene id is the
/// subdirectory name.
fn collect_map_files(dir: &Path) -> Result<Vec<SceneFile>, String> {
    let mut files = Vec::new();
    let entries = fs::read_dir(dir).map_err(|e| format!("read_dir: {}", e))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("dir entry: {}", e))?;
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }

        let scene_path = path.join("script.scene");
        if !scene_path.is_file() {
            continue;
        }

        let map_id = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
        if map_id.is_empty() {
            continue;
        }

        files.push(SceneFile {
            id: map_id,
            modified: modified_or_epoch(&scene_path),
            path: scene_path,
        });
    }
    Ok(files)
}

fn split_dep_metas(deps: Vec<DiskDependencyMeta>) -> (Vec<(PathBuf, SystemTime)>, Vec<u64>) {
    let mut paths = Vec::with_capacity(deps.len());
    let mut hashes = Vec::with_capacity(deps.len());
    for dep in deps {
        paths.push((dep.path, dep.modified));
        hashes.push(dep.content_hash);
    }
    (paths, hashes)
}

type ProbeEntry = Option<(String, SystemTime, u64)>;

fn probe_file<'a>(
    path: &Path,
    probe_cache: &'a mut HashMap<PathBuf, ProbeEntry>,
    import_cache: &mut DiskImportCache,
) -> &'a ProbeEntry {
    probe_cache.entry(path.to_path_buf()).or_insert_with(|| {
        let modified = fs::metadata(path).and_then(|m| m.modified()).ok()?;
        let text = fs::read_to_string(path).ok()?;
        let hash = content_hash(&text);
        import_cache.seed_file(path, &text, modified, hash);
        Some((text, modified, hash))
    })
}

fn meta_has_changed(
    meta: &SceneFileMeta,
    probe_cache: &mut HashMap<PathBuf, ProbeEntry>,
    import_cache: &mut DiskImportCache,
) -> bool {
    let own_changed = match probe_file(&meta.path, probe_cache, import_cache) {
        Some((_, new_modified, new_hash)) => {
            *new_modified != meta.modified || *new_hash != meta.content_hash
        }
        None => false,
    };
    if own_changed {
        return true;
    }
    meta.dependencies
        .iter()
        .enumerate()
        .any(|(idx, (dep_path, saved_mtime))| {
            match probe_file(dep_path, probe_cache, import_cache) {
                Some((_, new_modified, new_hash)) => {
                    *new_modified != *saved_mtime
                        || meta
                            .dependency_hashes
                            .get(idx)
                            .copied()
                            .is_none_or(|saved_hash| *new_hash != saved_hash)
                }
                // An imported file disappearing invalidates its importer so
                // `check_reload` surfaces the change while retaining the cached scene.
                None => true,
            }
        })
}

/// Read, compile, and register each discovered scene file. Returns the
/// number of scenes successfully loaded; the first read/compile error
/// aborts the batch.
fn compile_files<T>(
    scenes: &mut HashMap<String, T>,
    file_meta: &mut HashMap<String, SceneFileMeta>,
    files: Vec<SceneFile>,
    root_dir: Option<&Path>,
    import_cache: &mut DiskImportCache,
    compile: impl Fn(
        &str,
        &str,
        Option<&Path>,
        &mut DiskImportCache,
    ) -> Result<(T, Vec<DiskDependencyMeta>), String>,
) -> Result<usize, String> {
    let mut count = 0;
    for file in files {
        let source = fs::read_to_string(&file.path)
            .map_err(|e| format!("read {}: {}", file.path.display(), e))?;
        let own_hash = content_hash(&source);
        import_cache.seed_file(&file.path, &source, file.modified, own_hash);
        let (compiled, dep_metas) = compile(
            &source,
            &file.path.to_string_lossy(),
            root_dir,
            import_cache,
        )
        .map_err(|e| format!("compile {}: {}", file.path.display(), e))?;
        let (dependencies, dependency_hashes) = split_dep_metas(dep_metas);
        scenes.insert(file.id.clone(), compiled);
        file_meta.insert(
            file.id,
            SceneFileMeta {
                path: file.path,
                modified: file.modified,
                dependencies,
                content_hash: own_hash,
                dependency_hashes,
            },
        );
        count += 1;
    }
    Ok(count)
}

/// Recompile every tracked file whose mtime/content — or any transitive
/// `@import` dependency's mtime/content — changed since it was loaded.
/// Files that fail to read or compile keep their previous version and previous
/// tracked timestamps so fixing an imported error triggers a retry on the next
/// `check_reload`. Returns the ids of the scenes that changed on disk (whether
/// or not the recompile succeeded).
fn reload_changed<T>(
    scenes: &mut HashMap<String, T>,
    file_meta: &mut HashMap<String, SceneFileMeta>,
    root_dir: Option<&Path>,
    compile: impl Fn(
        &str,
        &str,
        Option<&Path>,
        &mut DiskImportCache,
    ) -> Result<(T, Vec<DiskDependencyMeta>), String>,
) -> Vec<String> {
    let mut probe_cache: HashMap<PathBuf, ProbeEntry> = HashMap::new();
    let mut import_cache = DiskImportCache::default();
    let mut changed: Vec<String> = file_meta
        .iter()
        .filter_map(|(scene_id, meta)| {
            meta_has_changed(meta, &mut probe_cache, &mut import_cache).then(|| scene_id.clone())
        })
        .collect();
    changed.sort();
    for scene_id in &changed {
        let meta_path = file_meta.get(scene_id).unwrap().path.clone();
        let probed = probe_file(&meta_path, &mut probe_cache, &mut import_cache).clone();
        if let Some((source, new_modified, own_hash)) = probed {
            if let Ok((compiled, dep_metas)) = compile(
                &source,
                &meta_path.to_string_lossy(),
                root_dir,
                &mut import_cache,
            ) {
                let (dependencies, dependency_hashes) = split_dep_metas(dep_metas);
                scenes.insert(scene_id.clone(), compiled);
                file_meta.insert(
                    scene_id.clone(),
                    SceneFileMeta {
                        path: meta_path,
                        modified: new_modified,
                        dependencies,
                        content_hash: own_hash,
                        dependency_hashes,
                    },
                );
            }
        }
    }
    changed
}

/// Disk provider for the native AST interpreter: compiles
/// `<scene-id>/script.scene` (and `shared/*.scene`) to [`GameScene`] ASTs at
/// runtime, mirroring [`SceneScriptProvider`] but for the AST path
/// (`--scripts-dir`-style hot reload without a JavaScript engine).
pub struct SceneAstProvider {
    pub scenes: HashMap<String, GameScene>,
    pub file_meta: HashMap<String, SceneFileMeta>,
    /// True after [`load_from_directory`](Self::load_from_directory): the
    /// whole provider came from a scripts directory and shadows the embedded
    /// ASTs entirely (mirrors the JS loader's all-or-nothing convention).
    /// When false, `scenes` only holds runtime injections/overrides and
    /// misses fall back to the embedded ASTs.
    pub disk_mode: bool,
    root_dir: Option<PathBuf>,
}

impl SceneAstProvider {
    pub fn new() -> Self {
        Self {
            scenes: HashMap::new(),
            file_meta: HashMap::new(),
            disk_mode: false,
            root_dir: None,
        }
    }

    pub fn get_scene(&self, map_id: &str) -> Option<&GameScene> {
        self.scenes.get(map_id)
    }

    pub fn has_scene(&self, map_id: &str) -> bool {
        self.scenes.contains_key(map_id)
    }

    pub fn load_from_directory(&mut self, dir: &Path) -> Result<usize, String> {
        self.disk_mode = true;
        if !dir.is_dir() {
            self.root_dir = None;
            return Ok(0);
        }
        let canon_root = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
        self.root_dir = Some(canon_root);
        let root_ref = self.root_dir.as_deref();
        let mut import_cache = DiskImportCache::default();
        let mut count = compile_files(
            &mut self.scenes,
            &mut self.file_meta,
            collect_shared_files(dir)?,
            root_ref,
            &mut import_cache,
            compile_scene_to_ast_with_disk_cache,
        )?;
        count += compile_files(
            &mut self.scenes,
            &mut self.file_meta,
            collect_map_files(dir)?,
            root_ref,
            &mut import_cache,
            compile_scene_to_ast_with_disk_cache,
        )?;
        Ok(count)
    }

    pub fn check_reload(&mut self) -> Vec<String> {
        reload_changed(
            &mut self.scenes,
            &mut self.file_meta,
            self.root_dir.as_deref(),
            compile_scene_to_ast_with_disk_cache,
        )
    }
}

/// Disk provider for the JavaScript script path: compiles
/// `<scene-id>/script.scene` to JS source at runtime, for engines that run
/// scenes through a JS interpreter.
pub struct SceneScriptProvider {
    pub scenes: HashMap<String, String>,
    pub file_meta: HashMap<String, SceneFileMeta>,
    root_dir: Option<PathBuf>,
}

impl SceneScriptProvider {
    pub fn new() -> Self {
        Self {
            scenes: HashMap::new(),
            file_meta: HashMap::new(),
            root_dir: None,
        }
    }

    pub fn get_script(&self, map_id: &str) -> Option<&str> {
        self.scenes.get(map_id).map(|s| s.as_str())
    }

    pub fn has_script(&self, map_id: &str) -> bool {
        self.scenes.contains_key(map_id)
    }

    pub fn load_from_directory(&mut self, dir: &Path) -> Result<usize, String> {
        if !dir.is_dir() {
            self.root_dir = None;
            return Ok(0);
        }
        let canon_root = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
        self.root_dir = Some(canon_root);
        let mut import_cache = DiskImportCache::default();
        compile_files(
            &mut self.scenes,
            &mut self.file_meta,
            collect_map_files(dir)?,
            self.root_dir.as_deref(),
            &mut import_cache,
            compile_scene_to_js_with_disk_cache,
        )
    }

    pub fn check_reload(&mut self) -> Vec<String> {
        reload_changed(
            &mut self.scenes,
            &mut self.file_meta,
            self.root_dir.as_deref(),
            compile_scene_to_js_with_disk_cache,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "dotzuki-dsl-disk-loader-{}-{}",
                name,
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn scene_source(scene_name: &str, storyline: &str, line: &str) -> String {
        format!(
            "game_scene {scene_name} {{\n    @storyline(\"{storyline}\") {{\n        @trigger(map = \"{scene_name}\", on_enter = true)\n        @speaker(\"Guide\") {{\n            \"{line}\"\n        }}\n    }}\n}}\n"
        )
    }

    /// Write `<dir>/<scene_id>/script.scene`.
    fn write_map_scene(dir: &Path, scene_id: &str, storyline: &str, line: &str) -> PathBuf {
        let map_dir = dir.join(scene_id);
        fs::create_dir_all(&map_dir).unwrap();
        let path = map_dir.join("script.scene");
        fs::write(&path, scene_source(scene_id, storyline, line)).unwrap();
        path
    }

    #[test]
    fn ast_provider_loads_map_and_shared_scenes() {
        let tmp = TempDir::new("ast-load");
        write_map_scene(&tmp.0, "StartTown", "intro", "Welcome!");
        let shared_dir = tmp.0.join("shared");
        fs::create_dir_all(&shared_dir).unwrap();
        fs::write(
            shared_dir.join("center.scene"),
            scene_source("center", "talkClerk", "Hello!"),
        )
        .unwrap();
        // Non-scene files and directories without script.scene are ignored.
        fs::write(tmp.0.join("notes.txt"), "not a scene").unwrap();
        fs::create_dir_all(tmp.0.join("EmptyDir")).unwrap();

        let mut provider = SceneAstProvider::new();
        let count = provider.load_from_directory(&tmp.0).unwrap();
        assert_eq!(count, 2);
        assert!(provider.disk_mode);
        assert!(provider.has_scene("StartTown"));
        assert!(provider.has_scene("shared/center"));
        assert!(!provider.has_scene("EmptyDir"));

        let town = provider.get_scene("StartTown").expect("StartTown AST");
        assert!(town.storylines.iter().any(|s| s.name == "intro"));
        let shared = provider.get_scene("shared/center").expect("shared AST");
        assert!(shared.storylines.iter().any(|s| s.name == "talkClerk"));
    }

    #[test]
    fn ast_provider_missing_dir_loads_zero_but_enters_disk_mode() {
        let mut provider = SceneAstProvider::new();
        let count = provider
            .load_from_directory(Path::new("/nonexistent/dotzuki-scenes"))
            .unwrap();
        assert_eq!(count, 0);
        assert!(provider.disk_mode);
    }

    #[test]
    fn script_provider_loads_js_and_ignores_shared_dir() {
        let tmp = TempDir::new("js-load");
        write_map_scene(&tmp.0, "StartTown", "intro", "Welcome!");
        let shared_dir = tmp.0.join("shared");
        fs::create_dir_all(&shared_dir).unwrap();
        fs::write(
            shared_dir.join("center.scene"),
            scene_source("center", "talkClerk", "Hello!"),
        )
        .unwrap();

        let mut provider = SceneScriptProvider::new();
        let count = provider.load_from_directory(&tmp.0).unwrap();
        assert_eq!(count, 1);
        assert!(provider.has_script("StartTown"));
        // The JS path has no shared-module convention.
        assert!(!provider.has_script("shared/center"));
        let js = provider.get_script("StartTown").expect("StartTown JS");
        assert!(js.contains("storyline_intro"), "generated JS: {}", js);
    }

    #[test]
    fn check_reload_is_quiet_until_a_file_changes() {
        let tmp = TempDir::new("reload-quiet");
        write_map_scene(&tmp.0, "StartTown", "intro", "Welcome!");
        let mut provider = SceneAstProvider::new();
        provider.load_from_directory(&tmp.0).unwrap();
        assert!(provider.check_reload().is_empty());
    }

    #[test]
    fn ast_provider_check_reload_recompiles_changed_files() {
        let tmp = TempDir::new("ast-reload");
        let path = write_map_scene(&tmp.0, "StartTown", "intro", "Welcome!");
        let mut provider = SceneAstProvider::new();
        provider.load_from_directory(&tmp.0).unwrap();

        // Force the tracked mtime into the past so the rewrite is detected
        // regardless of filesystem timestamp granularity.
        provider.file_meta.get_mut("StartTown").unwrap().modified = SystemTime::UNIX_EPOCH;
        fs::write(
            &path,
            scene_source("StartTown", "intro_v2", "Welcome back!"),
        )
        .unwrap();

        let changed = provider.check_reload();
        assert_eq!(changed, vec!["StartTown".to_string()]);
        let town = provider.get_scene("StartTown").expect("StartTown AST");
        assert!(town.storylines.iter().any(|s| s.name == "intro_v2"));
        // After the reload the tracked mtime matches the file again.
        assert!(provider.check_reload().is_empty());
    }

    #[test]
    fn script_provider_check_reload_recompiles_changed_files() {
        let tmp = TempDir::new("js-reload");
        let path = write_map_scene(&tmp.0, "StartTown", "intro", "Welcome!");
        let mut provider = SceneScriptProvider::new();
        provider.load_from_directory(&tmp.0).unwrap();

        provider.file_meta.get_mut("StartTown").unwrap().modified = SystemTime::UNIX_EPOCH;
        fs::write(
            &path,
            scene_source("StartTown", "intro_v2", "Welcome back!"),
        )
        .unwrap();

        let changed = provider.check_reload();
        assert_eq!(changed, vec!["StartTown".to_string()]);
        let js = provider.get_script("StartTown").expect("StartTown JS");
        assert!(js.contains("storyline_intro_v2"), "generated JS: {}", js);
    }

    #[test]
    fn check_reload_invalidates_importers_on_transitive_dependency_edits_for_ast_and_js() {
        let tmp = TempDir::new("transitive-import-reload");
        let shared_dir = tmp.0.join("shared");
        let town_dir = tmp.0.join("StartTown");
        fs::create_dir_all(&shared_dir).unwrap();
        fs::create_dir_all(&town_dir).unwrap();

        let leaf_path = shared_dir.join("leaf.scene");
        let mid_path = shared_dir.join("mid.scene");
        let town_path = town_dir.join("script.scene");

        fs::write(
            &leaf_path,
            "game_scene Leaf {\n  @storyline(\"leaf_v1\") {\n    setFlag(\"LEAF_V1\")\n  }\n}\n",
        )
        .unwrap();
        fs::write(
            &mid_path,
            "@import \"leaf.scene\"\ngame_scene Mid {\n  @storyline(\"mid_helper\") {\n    leaf_v1()\n  }\n}\n",
        )
        .unwrap();
        fs::write(
            &town_path,
            "@import \"../shared/mid.scene\"\ngame_scene StartTown {\n  @storylines {\n    mid_helper()\n  }\n}\n",
        )
        .unwrap();

        let mut ast_provider = SceneAstProvider::new();
        ast_provider.load_from_directory(&tmp.0).unwrap();
        let mut js_provider = SceneScriptProvider::new();
        js_provider.load_from_directory(&tmp.0).unwrap();

        assert!(ast_provider
            .get_scene("StartTown")
            .unwrap()
            .storylines
            .iter()
            .any(|s| s.name == "leaf_v1"));
        assert!(js_provider
            .get_script("StartTown")
            .unwrap()
            .contains("LEAF_V1"));

        // Backdate tracked mtimes on `leaf.scene` (both its own entry in AST provider
        // and transitive dependency records in importers) so the rewrite triggers
        // regardless of filesystem timestamp resolution.
        if let Some(leaf_meta) = ast_provider.file_meta.get_mut("shared/leaf") {
            leaf_meta.modified = SystemTime::UNIX_EPOCH;
        }
        for meta in ast_provider.file_meta.values_mut() {
            for (dep, mtime) in &mut meta.dependencies {
                if dep.ends_with("leaf.scene") {
                    *mtime = SystemTime::UNIX_EPOCH;
                }
            }
        }
        for meta in js_provider.file_meta.values_mut() {
            for (dep, mtime) in &mut meta.dependencies {
                if dep.ends_with("leaf.scene") {
                    *mtime = SystemTime::UNIX_EPOCH;
                }
            }
        }

        // Update ONLY `leaf.scene` + `mid.scene` call target? No — keep `leaf_v1` signature
        // AND add `leaf_v2` + `"LEAF_V2"` inside `leaf.scene` WITHOUT touching `mid.scene`
        // or `StartTown/script.scene` at all!
        fs::write(
            &leaf_path,
            "game_scene Leaf {\n  @storyline(\"leaf_v1\") {\n    setFlag(\"LEAF_V2\")\n  }\n  @storyline(\"leaf_v2\") {\n    heal()\n  }\n}\n",
        )
        .unwrap();

        let ast_changed = ast_provider.check_reload();
        assert_eq!(
            ast_changed,
            vec![
                "StartTown".to_string(),
                "shared/leaf".to_string(),
                "shared/mid".to_string()
            ],
            "editing leaf.scene must invalidate transitive importers in SceneAstProvider"
        );
        assert!(ast_provider
            .get_scene("StartTown")
            .unwrap()
            .storylines
            .iter()
            .any(|s| s.name == "leaf_v2"));
        assert!(ast_provider.check_reload().is_empty());

        let js_changed = js_provider.check_reload();
        assert_eq!(
            js_changed,
            vec!["StartTown".to_string()],
            "editing leaf.scene must invalidate transitive importers in SceneScriptProvider"
        );
        let updated_js = js_provider.get_script("StartTown").unwrap();
        assert!(
            updated_js.contains("LEAF_V2") && updated_js.contains("storyline_leaf_v2"),
            "recompiled JS must embed updated transitive import, got:\n{updated_js}"
        );
        assert!(js_provider.check_reload().is_empty());

        // Now replace `leaf.scene` with a restored backup whose mtime moves BACKWARD
        // in time (`UNIX_EPOCH + 1_000_000s`, older than the current wall-clock mtime)
        // AND verify both providers reload the older dependency and settle back to quiet!
        fs::write(
            &leaf_path,
            "game_scene Leaf {\n  @storyline(\"leaf_v1\") {\n    setFlag(\"LEAF_RESTORED_OLD\")\n  }\n}\n",
        )
        .unwrap();
        let older_time = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000);
        fs::OpenOptions::new()
            .write(true)
            .open(&leaf_path)
            .unwrap()
            .set_modified(older_time)
            .unwrap();

        let ast_back_changed = ast_provider.check_reload();
        assert_eq!(
            ast_back_changed,
            vec![
                "StartTown".to_string(),
                "shared/leaf".to_string(),
                "shared/mid".to_string()
            ],
            "backward mtime replacement on imported dependency must trigger SceneAstProvider reload"
        );
        assert!(!ast_provider
            .get_scene("StartTown")
            .unwrap()
            .storylines
            .iter()
            .any(|s| s.name == "leaf_v2"));
        assert!(ast_provider.check_reload().is_empty());

        let js_back_changed = js_provider.check_reload();
        assert_eq!(
            js_back_changed,
            vec!["StartTown".to_string()],
            "backward mtime replacement on imported dependency must trigger SceneScriptProvider reload"
        );
        let restored_js = js_provider.get_script("StartTown").unwrap();
        assert!(
            restored_js.contains("LEAF_RESTORED_OLD") && !restored_js.contains("storyline_leaf_v2"),
            "recompiled JS must reflect older restored import, got:\n{restored_js}"
        );
        assert!(js_provider.check_reload().is_empty());
    }

    #[test]
    fn many_scenes_sharing_one_helper_load_and_reload_without_rescanning_unreferenced_files() {
        let tmp = TempDir::new("batch-shared-helper");
        let shared_dir = tmp.0.join("shared");
        fs::create_dir_all(&shared_dir).unwrap();
        let helper_path = shared_dir.join("helper.scene");
        fs::write(
            &helper_path,
            "game_scene Helper {\n  @storyline(\"shared_step\") {\n    setFlag(\"V1\")\n  }\n}\n",
        )
        .unwrap();

        for i in 0..16 {
            let map_dir = tmp.0.join(format!("Map{i:02}"));
            fs::create_dir_all(&map_dir).unwrap();
            fs::write(
                map_dir.join("script.scene"),
                format!(
                    "@import \"../shared/helper.scene\"\ngame_scene Map{i:02} {{\n  @storylines {{\n    shared_step()\n  }}\n}}\n"
                ),
            )
            .unwrap();
        }

        let mut ast_provider = SceneAstProvider::new();
        assert_eq!(ast_provider.load_from_directory(&tmp.0).unwrap(), 17);
        let mut js_provider = SceneScriptProvider::new();
        assert_eq!(js_provider.load_from_directory(&tmp.0).unwrap(), 16);

        assert!(ast_provider.check_reload().is_empty());
        assert!(js_provider.check_reload().is_empty());

        fs::write(
            &helper_path,
            "game_scene Helper {\n  @storyline(\"shared_step\") {\n    setFlag(\"V2\")\n  }\n}\n",
        )
        .unwrap();
        assert_eq!(ast_provider.check_reload().len(), 17);
        assert_eq!(js_provider.check_reload().len(), 16);
        let map15_js = js_provider.get_script("Map15").unwrap();
        assert!(
            map15_js.contains("V2") && !map15_js.contains("V1"),
            "expected Map15 JS to embed updated helper V2, got:\n{map15_js}"
        );
    }
}
