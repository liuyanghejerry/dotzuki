//! An offline Xiaohongshu Mini Tool. Images carry the immutable runner data and
//! the DZPK losslessly through the container's local image loader.
use std::fs;
use std::io::{Seek, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{bail, ensure, Context, Result};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::{bundle, export, wasi_runtime};

const ZIP_LIMIT: u64 = 10 * 1024 * 1024;
const SCRIPT_LIMIT: usize = 15 * 1024 * 1024;
const EXPANDED_LIMIT: usize = 30 * 1024 * 1024;
const TILE_WIDTH: usize = 1024;
const TILE_BYTES: usize = TILE_WIDTH * TILE_WIDTH * 3;
const RUNTIME_HEADER: &[u8] = b"/* Dotzuki Mini Tool player v1 */";

pub fn run(
    project: PathBuf,
    out: Option<PathBuf>,
    runtime: Option<PathBuf>,
    save_key: Option<String>,
    lang: Option<String>,
    force: bool,
) -> Result<PathBuf> {
    let project = project.canonicalize().context("open game project")?;
    let title = export::gate_diagnostics(&project, force)?.manifest.name;
    let out = out.unwrap_or_else(|| project.join("dist/xiaohongshu"));
    let existing = out.canonicalize().ok();
    ensure!(
        !existing.as_ref().is_some_and(|p| project.starts_with(p)),
        "choose an output directory separate from the source project"
    );
    let files = bundle::collect_excluding(
        &project,
        existing.as_deref(),
        bundle::MAX_FILE_BYTES,
        bundle::MAX_TOTAL_BYTES,
    )?;
    let pack = bundle::serialize_pack(&files)?;
    let runtime = locate_runtime(runtime)?;
    let player = fs::read(runtime.join("player.js")).context("read Xiaohongshu player.js")?;
    ensure!(
        player.len() <= SCRIPT_LIMIT,
        "Xiaohongshu player.js exceeds 15 MiB"
    );
    let memory = fs::read(runtime.join("memory.bin")).context("read Xiaohongshu memory.bin")?;
    ensure!(
        player.starts_with(RUNTIME_HEADER) && !memory.is_empty(),
        "invalid Xiaohongshu player; use the directory from build-xiaohongshu-runtime.mjs"
    );

    let key = save_key.unwrap_or_else(|| export::default_save_key(&title));
    let html = format!(
        include_str!("../templates/xiaohongshu/index.html"),
        title = export::html_escape(&title),
        key = export::html_escape(&key),
        lang = lang.as_deref().unwrap_or(""),
        memory_size = memory.len(),
        game_size = pack.len(),
    );
    fs::create_dir_all(&out)?;
    let mut tmp = tempfile::NamedTempFile::new_in(&out)?;
    let mut zip = ZipWriter::new(tmp.as_file_mut());
    let mut expanded = 0;
    for (name, data) in [
        ("index.html", html.as_bytes()),
        ("player.js", player.as_slice()),
    ] {
        add_entry(
            &mut zip,
            &mut expanded,
            name,
            data,
            CompressionMethod::Deflated,
        )?;
    }
    for (prefix, bytes) in [("memory", &memory), ("game", &pack)] {
        for (index, tile) in bytes.chunks(TILE_BYTES).enumerate() {
            let name = format!("assets/{prefix}-{index}.png");
            add_entry(
                &mut zip,
                &mut expanded,
                &name,
                &rgb_tile(tile)?,
                CompressionMethod::Stored,
            )?;
        }
    }
    zip.finish()?;
    let size = tmp.as_file().metadata()?.len();
    ensure!(
        size <= ZIP_LIMIT,
        "Xiaohongshu ZIP exceeds 10 MiB ({size} bytes)"
    );
    let path = out.join("game.zip");
    tmp.persist(&path)
        .with_context(|| format!("write {}", path.display()))?;
    println!(
        "Exported Xiaohongshu Mini Tool to {} ({size} bytes)",
        path.display()
    );
    Ok(path)
}

fn add_entry<W: Write + Seek>(
    zip: &mut ZipWriter<W>,
    total: &mut usize,
    name: &str,
    data: &[u8],
    method: CompressionMethod,
) -> Result<()> {
    *total += data.len();
    ensure!(
        *total <= EXPANDED_LIMIT,
        "Xiaohongshu files exceed 30 MiB uncompressed"
    );
    zip.start_file(
        name,
        SimpleFileOptions::default().compression_method(method),
    )?;
    zip.write_all(data)?;
    Ok(())
}

fn rgb_tile(data: &[u8]) -> Result<Vec<u8>> {
    let width = data.len().div_ceil(3).min(TILE_WIDTH);
    let height = data.len().div_ceil(width * 3);
    let mut rgb = data.to_vec();
    rgb.resize(width * height * 3, 0);
    let mut output = Vec::new();
    let mut encoder = png::Encoder::new(&mut output, width as u32, height as u32);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    // Packed bytes have no photographic gradients. Filtering adds time and size.
    encoder.set_filter(png::Filter::NoFilter);
    encoder.write_header()?.write_image_data(&rgb)?;
    Ok(output)
}

fn locate_runtime(path: Option<PathBuf>) -> Result<PathBuf> {
    if let Some(path) =
        path.or_else(|| std::env::var_os("DOTZUKI_XIAOHONGSHU_RUNTIME").map(PathBuf::from))
    {
        return Ok(path);
    }
    let script =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/build-xiaohongshu-runtime.mjs");
    if !script.is_file() {
        bail!("supply --xiaohongshu-runtime <directory> containing a prebuilt player.js and memory.bin");
    }
    let wasm = wasi_runtime::build("mini-tool")?;
    let output = Command::new("node")
        .arg(script)
        .arg(wasm)
        .stderr(std::process::Stdio::inherit())
        .output()
        .context(
            "prepare Xiaohongshu player (install Node.js and npm, or use --xiaohongshu-runtime)",
        )?;
    ensure!(
        output.status.success(),
        "Xiaohongshu player preparation failed"
    );
    Ok(PathBuf::from(std::str::from_utf8(&output.stdout)?.trim()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Read};

    #[test]
    fn data_tile_round_trips_bytes_and_only_pads_the_last_row() {
        let data: Vec<u8> = (0..TILE_WIDTH * 3 + 5).map(|i| (i % 251) as u8).collect();
        let tile = rgb_tile(&data).unwrap();
        let mut reader = png::Decoder::new(Cursor::new(tile)).read_info().unwrap();
        let mut rgb = vec![0; reader.output_buffer_size().unwrap()];
        let frame = reader.next_frame(&mut rgb).unwrap();
        assert_eq!((frame.width, frame.height), (TILE_WIDTH as u32, 2));
        assert_eq!(frame.color_type, png::ColorType::Rgb);
        assert_eq!(&rgb[..data.len()], data);
        assert!(rgb[data.len()..].iter().all(|&b| b == 0));
    }

    #[test]
    fn zip_has_a_root_entry_and_a_failed_reexport_preserves_it() {
        let temp = tempfile::tempdir().unwrap();
        let runtime = temp.path().join("runtime");
        fs::create_dir(&runtime).unwrap();
        fs::write(runtime.join("player.js"), RUNTIME_HEADER).unwrap();
        fs::write(runtime.join("memory.bin"), [1, 2, 3]).unwrap();
        let tutorial = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/your-first-game");
        let out = temp.path().join("output");
        let export = || {
            run(
                tutorial.clone(),
                Some(out.clone()),
                Some(runtime.clone()),
                Some("my<&\"save".into()),
                Some("en".into()),
                false,
            )
        };
        let path = export().unwrap();
        let first = fs::read(&path).unwrap();
        let mut zip = zip::ZipArchive::new(Cursor::new(&first)).unwrap();
        let mut html = String::new();
        zip.by_name("index.html")
            .unwrap()
            .read_to_string(&mut html)
            .unwrap();
        assert!(html.contains("my&lt;&amp;&quot;save"));
        assert!(html.contains("data-language=\"en\""));
        assert!(zip.by_name("assets/game-0.png").is_ok());
        assert!(zip.by_name("assets/memory-0.png").is_ok());
        fs::OpenOptions::new()
            .write(true)
            .open(runtime.join("player.js"))
            .unwrap()
            .set_len(SCRIPT_LIMIT as u64 + 1)
            .unwrap();
        assert!(export().unwrap_err().to_string().contains("15 MiB"));
        assert_eq!(fs::read(path).unwrap(), first);
    }
}
