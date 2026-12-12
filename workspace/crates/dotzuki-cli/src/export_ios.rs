//! iOS export: an Xcode / XcodeGen Swift + Metal project backed by the common mobile ABI.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};

use crate::{bundle, export};

/// CLI arguments for `dotzuki export --ios`.
pub struct IosExportArgs {
    pub dir: PathBuf,
    pub out: Option<PathBuf>,
    pub mobile_lib: Option<PathBuf>,
    pub force: bool,
}

struct TemplateFile {
    path: &'static str,
    body: &'static str,
}

macro_rules! template {
    ($path:literal) => {
        TemplateFile {
            path: $path,
            body: include_str!(concat!("../templates/ios/", $path)),
        }
    };
}

const TEMPLATES: &[TemplateFile] = &[
    template!("project.yml"),
    template!("README.md"),
    template!("Sources/DotzukiBridge.h"),
    template!("Sources/DotzukiApp.swift"),
    template!("Sources/PlayerLayout.swift"),
    template!("Sources/WindowHost.swift"),
    template!("Sources/PlayerRegions.swift"),
    template!("Sources/Screen.metal"),
    template!("Sources/Info.plist"),
];

pub fn run(args: &IosExportArgs) -> Result<PathBuf> {
    let diagnostics = export::gate_diagnostics(&args.dir, args.force)?;
    let files =
        bundle::collect_project_files(&args.dir).context("failed to collect project files")?;
    let mobile_lib = locate_mobile_lib(args.mobile_lib.as_deref())?;
    let out = args
        .out
        .clone()
        .unwrap_or_else(|| args.dir.join("dist").join("ios"));
    let canonical_dir = fs::canonicalize(&args.dir).ok();
    let bundle_source = canonical_dir
        .as_deref()
        .unwrap_or(&args.dir)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(&diagnostics.manifest.name);
    let slug = app_slug(bundle_source);
    write_project(
        &out,
        &diagnostics.manifest.name,
        &slug,
        &format!("com.dotzuki.{slug}"),
        &bundle::serialize_pack(&files)?,
        mobile_lib.as_deref(),
    )?;
    println!("Exported iOS Xcode project to {}", out.display());
    println!("  Run `xcodegen generate` inside the exported folder and open {slug}.xcodeproj.");
    Ok(out)
}

fn write_project(
    out: &Path,
    app_name: &str,
    slug: &str,
    bundle_id: &str,
    pack: &[u8],
    mobile_lib: Option<&Path>,
) -> Result<()> {
    fs::create_dir_all(out).with_context(|| format!("failed to create {}", out.display()))?;
    for file in TEMPLATES {
        let dest = out.join(file.path);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        let body = file
            .body
            .replace("__APP_NAME__", &xml_escape(app_name))
            .replace("__APP_SLUG__", slug)
            .replace("__BUNDLE_ID__", bundle_id);
        fs::write(&dest, body).with_context(|| format!("failed to write {}", dest.display()))?;
    }
    let header_dest = out.join("Include/dotzuki_runner_mobile.h");
    fs::create_dir_all(header_dest.parent().unwrap())?;
    fs::write(
        &header_dest,
        include_str!("../templates/mobile/dotzuki_runner_mobile.h"),
    )
    .with_context(|| format!("failed to write {}", header_dest.display()))?;

    let pack_dest = out.join("Resources/project.pack");
    fs::create_dir_all(pack_dest.parent().unwrap())?;
    fs::write(&pack_dest, pack)
        .with_context(|| format!("failed to write {}", pack_dest.display()))?;

    let libs_dir = out.join("Libs");
    fs::create_dir_all(&libs_dir)?;
    if let Some(lib_src) = mobile_lib {
        let lib_dest = libs_dir.join("libdotzuki_runner_mobile.a");
        fs::copy(lib_src, &lib_dest).with_context(|| {
            format!(
                "failed to copy {} to {}",
                lib_src.display(),
                lib_dest.display()
            )
        })?;
    }
    Ok(())
}

fn locate_mobile_lib(explicit: Option<&Path>) -> Result<Option<PathBuf>> {
    if let Some(path) = explicit {
        if !path.is_file() {
            bail!("--mobile-lib {} does not exist", path.display());
        }
        return Ok(Some(path.to_path_buf()));
    }
    if let Ok(env_path) = std::env::var("DOTZUKI_IOS_MOBILE_LIB") {
        let path = PathBuf::from(env_path);
        if path.is_file() {
            return Ok(Some(path));
        }
    }
    // Check workspace release target if running from a source checkout on macOS.
    let candidate = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/aarch64-apple-ios/release/libdotzuki_runner_mobile.a");
    if candidate.is_file() {
        return Ok(Some(candidate));
    }
    Ok(None)
}

fn app_slug(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        }
    }
    if out.is_empty() || out.starts_with(|c: char| c.is_ascii_digit()) {
        format!("dotzuki{out}")
    } else {
        out
    }
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    static NEXT: AtomicU32 = AtomicU32::new(0);

    #[test]
    fn write_ios_project_emits_xcodegen_swift_header_and_pack() {
        let id = NEXT.fetch_add(1, Ordering::SeqCst);
        let dir =
            std::env::temp_dir().join(format!("dotzuki-ios-export-{}-{id}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let fake_lib = dir.join("fake.a");
        fs::create_dir_all(&dir).unwrap();
        fs::write(&fake_lib, b"!<arch>\n").unwrap();

        let out = dir.join("ios");
        write_project(
            &out,
            "Moonvale",
            "moonvale",
            "com.dotzuki.moonvale",
            b"DZPKTEST",
            Some(&fake_lib),
        )
        .unwrap();

        let yml = fs::read_to_string(out.join("project.yml")).unwrap();
        assert!(yml.contains("PRODUCT_BUNDLE_IDENTIFIER: \"com.dotzuki.moonvale\""));
        assert!(yml.contains("PRODUCT_NAME: \"Moonvale\""));
        assert!(out.join("Include/dotzuki_runner_mobile.h").is_file());
        assert!(out.join("Sources/DotzukiBridge.h").is_file());
        for source in [
            "DotzukiApp.swift",
            "PlayerLayout.swift",
            "WindowHost.swift",
            "PlayerRegions.swift",
        ] {
            assert!(out.join("Sources").join(source).is_file(), "{source}");
        }
        let swift = fs::read_to_string(out.join("Sources/DotzukiApp.swift")).unwrap();
        for sym in [
            "dotzuki_mobile_create",
            "dotzuki_mobile_destroy",
            "dotzuki_mobile_tick",
            "dotzuki_mobile_copy_frame",
            "dotzuki_mobile_audio_fill",
            "dotzuki_mobile_export_save",
            "dotzuki_mobile_frame_len",
        ] {
            assert!(swift.contains(sym), "DotzukiApp.swift missing {sym}");
        }
        assert!(out.join("Sources/Info.plist").is_file());
        assert_eq!(
            fs::read(out.join("Resources/project.pack")).unwrap(),
            b"DZPKTEST"
        );
        assert!(out.join("Libs/libdotzuki_runner_mobile.a").is_file());

        let _ = fs::remove_dir_all(&dir);
    }
}
