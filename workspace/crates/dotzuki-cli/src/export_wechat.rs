//! WeChat Mini Game export. A small main package loads the shared mobile
//! runtime and the project's DZPK bytes from an ordinary code subpackage.
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use wasmparser::{ExternalKind, Parser, Payload};

use crate::{bundle, export};

pub struct WechatExport {
    pub dir: PathBuf,
    pub out: Option<PathBuf>,
    pub wechat_runtime: Option<PathBuf>,
    pub appid: Option<String>,
    pub save_key: Option<String>,
    pub lang: Option<String>,
    pub force: bool,
}

const MAIN_LIMIT: usize = 4 * 1024 * 1024;
const TOTAL_LIMIT: usize = 30 * 1024 * 1024;
const TEMPLATES: &[(&str, &[u8])] = &[
    (
        "game.js",
        include_bytes!("../templates/wechat-game/game.js"),
    ),
    (
        "runtime.js",
        include_bytes!("../templates/wechat-game/runtime.js"),
    ),
    (
        "display.js",
        include_bytes!("../templates/wechat-game/display.js"),
    ),
    (
        "controls.js",
        include_bytes!("../templates/wechat-game/controls.js"),
    ),
    (
        "audio.js",
        include_bytes!("../templates/wechat-game/audio.js"),
    ),
    (
        "game.json",
        br#"{"deviceOrientation":"portrait","subpackages":[{"name":"content","root":"content/"}]}"#,
    ),
];
const SUBPACKAGE_ENTRY: &[u8] = b"// WeChat subpackage entry.\n";

pub fn run(args: WechatExport) -> Result<PathBuf> {
    let project = fs::canonicalize(&args.dir).context("open game project")?;
    let diagnostics = export::gate_diagnostics(&project, args.force)?;
    let title = diagnostics.manifest.name;
    let out = args.out.unwrap_or_else(|| project.join("dist/wechat-game"));
    let existing = out.canonicalize().ok();
    if existing
        .as_ref()
        .is_some_and(|path| project.starts_with(path))
    {
        bail!("choose an output directory separate from the source project");
    }
    let files = bundle::collect_excluding(
        &project,
        existing.as_deref(),
        bundle::MAX_FILE_BYTES,
        bundle::MAX_TOTAL_BYTES,
    )?;
    let pack = bundle::serialize_pack(&files)?;
    let project_config = project_config(&out, &title, args.appid)?;
    let settings = serde_json::to_string(&json!({
        "saveKey": args.save_key.unwrap_or_else(|| export::default_save_key(&title)),
        "language": args.lang,
    }))?;
    let settings = format!("module.exports = {settings}\n");
    let main_bytes = settings.len() + TEMPLATES.iter().map(|(_, data)| data.len()).sum::<usize>();
    if main_bytes > MAIN_LIMIT {
        bail!("WeChat Mini Game exceeds the 4 MiB main package limit ({main_bytes} bytes)");
    }
    let runtime_path = locate_runtime(args.wechat_runtime)?;
    let wasm = fs::read(&runtime_path)
        .with_context(|| format!("read WeChat runtime {}", runtime_path.display()))?;
    check_runtime(&wasm)?;
    let mut compressed = Vec::new();
    brotli::CompressorReader::new(&wasm[..], 32 * 1024, 6, 22).read_to_end(&mut compressed)?;
    let total = main_bytes + SUBPACKAGE_ENTRY.len() + pack.len() + compressed.len();
    if total > TOTAL_LIMIT {
        bail!("WeChat Mini Game exceeds the 30 MiB package limit ({total} bytes, including {} bytes of game content)", pack.len());
    }

    let game = out.join("minigame");
    fs::create_dir_all(game.join("content"))?;
    for (name, data) in TEMPLATES {
        write_file(&game.join(name), data)?;
    }
    write_file(&game.join("settings.js"), settings.as_bytes())?;
    write_file(&game.join("content/game.js"), SUBPACKAGE_ENTRY)?;
    write_file(&game.join("content/runner.wasm.br"), &compressed)?;
    write_file(&game.join("content/game.bin"), &pack)?;
    write_file(&out.join("project.config.json"), &project_config)?;
    println!("exported WeChat Mini Game to {} ({total} bytes). Import this directory in WeChat DevTools.", out.display());
    Ok(out)
}

fn project_config(out: &Path, title: &str, appid: Option<String>) -> Result<Vec<u8>> {
    let file = out.join("project.config.json");
    let mut config: Value = match fs::read(&file) {
        Ok(data) => {
            serde_json::from_slice(&data).with_context(|| format!("parse {}", file.display()))?
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!({}),
        Err(e) => return Err(e.into()),
    };
    let obj = config
        .as_object_mut()
        .context("project.config.json must contain an object")?;
    obj.insert("compileType".into(), json!("game"));
    obj.insert("miniprogramRoot".into(), json!("minigame/"));
    obj.insert("projectname".into(), json!(title));
    if let Some(appid) = appid {
        obj.insert("appid".into(), json!(appid));
    }
    obj.entry("appid").or_insert(json!("touristappid"));
    obj.entry("setting").or_insert(json!({"es6": true}));
    Ok(serde_json::to_vec_pretty(&config)?)
}

fn write_file(path: &Path, data: &[u8]) -> Result<()> {
    let mut file = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
    file.write_all(data)?;
    file.persist(path)
        .with_context(|| format!("write {}", path.display()))?;
    Ok(())
}

fn locate_runtime(path: Option<PathBuf>) -> Result<PathBuf> {
    if let Some(path) =
        path.or_else(|| std::env::var_os("DOTZUKI_WECHAT_RUNTIME").map(PathBuf::from))
    {
        return Ok(path);
    }
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    if !workspace
        .join("crates/dotzuki-runner-mobile/Cargo.toml")
        .is_file()
    {
        bail!("supply --wechat-runtime <dotzuki_runner_mobile.wasm> from a wasm32-wasip1 release build");
    }
    let output = Command::new("cargo")
        .current_dir(&workspace)
        .args([
            "build",
            "--locked",
            "--release",
            "--lib",
            "-p",
            "dotzuki-runner-mobile",
            "--features",
            "modern-audio",
            "--target",
            "wasm32-wasip1",
            "--message-format=json-render-diagnostics",
        ])
        .stderr(std::process::Stdio::inherit())
        .output()
        .context("run cargo to build the WeChat runtime")?;
    if !output.status.success() {
        bail!("WeChat runtime build failed. Install the target with ‘rustup target add wasm32-wasip1’ or supply --wechat-runtime");
    }
    for line in output.stdout.split(|b| *b == b'\n') {
        if let Ok(msg) = serde_json::from_slice::<Value>(line) {
            if msg["target"]["name"] == "dotzuki_runner_mobile" {
                if let Some(paths) = msg["filenames"].as_array() {
                    if let Some(path) = paths
                        .iter()
                        .filter_map(Value::as_str)
                        .find(|s| s.ends_with(".wasm"))
                    {
                        return Ok(PathBuf::from(path));
                    }
                }
            }
        }
    }
    bail!("cargo did not emit the WeChat runtime")
}

// Report a browser runner or an older mobile library before writing the project.
fn check_runtime(bytes: &[u8]) -> Result<()> {
    let mut exports_by_name = BTreeMap::new();
    for payload in Parser::new(0).parse_all(bytes) {
        if let Payload::ExportSection(exports) = payload.context("invalid WeChat Wasm module")? {
            for item in exports {
                let item = item?;
                if item.kind == ExternalKind::Global {
                    bail!("WeChat iOS cannot load exported globals; use the wasm32-wasip1 mobile runtime");
                }
                exports_by_name.insert(item.name, item.kind);
            }
        }
    }
    for name in [
        "memory",
        "dotzuki_alloc",
        "dotzuki_free",
        "dotzuki_mobile_create",
        "dotzuki_mobile_abi_version",
        "dotzuki_mobile_tick",
        "dotzuki_mobile_width",
        "dotzuki_mobile_height",
        "dotzuki_mobile_copy_frame_update",
        "dotzuki_mobile_audio_fill",
        "dotzuki_mobile_export_save",
        "dotzuki_mobile_import_save",
        "dotzuki_mobile_last_error",
        "dotzuki_mobile_pointer_click",
        "dotzuki_mobile_cancel_pointer_input",
    ] {
        let kind = if name == "memory" {
            ExternalKind::Memory
        } else {
            ExternalKind::Func
        };
        if exports_by_name.get(name) != Some(&kind) {
            bail!("invalid WeChat runtime: missing {name}. Build dotzuki-runner-mobile for wasm32-wasip1");
        }
    }
    Ok(())
}
