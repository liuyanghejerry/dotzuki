use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{bail, Context, Result};
use serde_json::Value;

/// Build the shared mobile C ABI and honor Cargo's configured artifact directory.
pub fn build(profile: &str) -> Result<PathBuf> {
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    if !workspace
        .join("crates/dotzuki-runner-mobile/Cargo.toml")
        .is_file()
    {
        bail!("the mobile runner source is unavailable; supply a prebuilt runtime for this export target");
    }
    let output = Command::new("cargo")
        .current_dir(&workspace)
        .args([
            "build",
            "--locked",
            "--profile",
            profile,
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
        .context("run cargo to build the WASI mobile runtime")?;
    if !output.status.success() {
        bail!("WASI mobile runtime build failed. Install the target with ‘rustup target add wasm32-wasip1’");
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
    bail!("cargo did not emit the WASI mobile runtime")
}
