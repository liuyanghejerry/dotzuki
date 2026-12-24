mod bundle;
mod check;
mod export;
mod export_android;
mod export_harmony;
mod export_ios;
mod export_native;
mod export_wechat;
mod export_xiaohongshu;
mod mcp;
mod midi;
mod player;
mod run;
mod runner_pkg;
mod scaffold;
mod sim_cmd;
mod templates;
mod wasi_runtime;

// The manifest model lives in dotzuki-runner (shared with the runtime); this
// re-export keeps `crate::manifest::…` paths in check/scaffold unchanged.
use dotzuki_runner::manifest;

use std::path::PathBuf;

use clap::{ArgGroup, Parser, Subcommand};

#[derive(Parser)]
#[command(
    name = "dotzuki",
    version,
    about = "dotzuki-engine game project tool — scaffold, check and run zero-Rust game projects"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Scaffold a new game project (layout per docs/reference/project-manifest.md)
    New {
        /// Project directory name; must be a slug: [a-z0-9][a-z0-9-]*
        name: String,
        /// Parent directory for the new project (default: current directory)
        #[arg(long)]
        dir: Option<PathBuf>,
        /// Display name stored in the manifest (default: the slug)
        #[arg(long)]
        title: Option<String>,
        /// Project template: "empty" (default) or "your-first-game" (the
        /// tutorial project from docs/tutorials/your-first-game.md)
        #[arg(long)]
        template: Option<String>,
    },
    /// Compile-check a project's DSL files, data records, maps and cross-references
    Check {
        /// Project root containing .dotzuki-editor.json (optional with --rules-only)
        #[arg(required_unless_present = "rules_only")]
        dir: Option<PathBuf>,
        /// Validate a standalone `rules.ron` file with the runtime `dotzuki-rules` parser
        #[arg(long)]
        rules_only: Option<PathBuf>,
        /// Promote advisory cross-reference warnings to blocking errors
        #[arg(long)]
        strict: bool,
        /// Emit structured JSON diagnostics on stdout
        #[arg(long)]
        json: bool,
    },
    /// Headless Monte Carlo battle simulator and scripted playtest state oracle
    Simulate {
        #[command(subcommand)]
        command: sim_cmd::SimulateCommand,
    },
    /// Start the Model Context Protocol (MCP) JSON-RPC 2.0 server over stdio
    Mcp {
        /// Default project root containing .dotzuki-editor.json (defaults to current dir)
        #[arg(long)]
        project: Option<PathBuf>,
    },
    /// Export a project to a distributable form
    #[command(group = ArgGroup::new("target").required(true).multiple(false))]
    Export {
        /// Project root containing .dotzuki-editor.json
        dir: PathBuf,
        /// Export a static web site (index.html + game.dzpk + wasm runner)
        #[arg(long, group = "target")]
        web: bool,
        /// Export a native app directory (dotzuki-player binary + game.dzpk)
        #[arg(long, group = "target")]
        native: bool,
        /// Export an Android Studio project
        #[arg(long, group = "target")]
        android: bool,
        /// Export a HarmonyOS DevEco Studio project
        #[arg(long, group = "target")]
        harmony: bool,
        /// Export a WeChat Mini Game project for WeChat DevTools
        #[arg(long, group = "target")]
        wechat_game: bool,
        /// Export an offline Xiaohongshu Mini Tool ZIP
        #[arg(long, group = "target")]
        xiaohongshu: bool,
        /// Export an iOS Xcode / XcodeGen project (Swift + Metal)
        #[arg(long, group = "target")]
        ios: bool,
        /// Prebuilt JavaScript player directory for a Xiaohongshu Mini Tool
        #[arg(long, requires = "xiaohongshu")]
        xiaohongshu_runtime: Option<PathBuf>,
        /// Prebuilt WASI mobile runner for a WeChat Mini Game
        #[arg(long, requires = "wechat_game")]
        wechat_runtime: Option<PathBuf>,
        /// WeChat Mini Game AppID (defaults to the existing project's AppID or tourist mode)
        #[arg(long, requires = "wechat_game")]
        appid: Option<String>,
        /// Output directory (default: <project>/dist/<target>)
        #[arg(long)]
        out: Option<PathBuf>,
        /// Use this prebuilt dotzuki-runner-web wasm package directory
        /// instead of the workspace one (no wasm-pack needed)
        #[arg(long, requires = "web")]
        runner_pkg: Option<PathBuf>,
        /// Rebuild the runner wasm package with wasm-pack even when a
        /// prebuilt one exists
        #[arg(long, requires = "web")]
        rebuild_runner: bool,
        /// Use this prebuilt dotzuki-player binary instead of building it
        /// with cargo (needed when this CLI was built outside the dotzuki
        /// source tree)
        #[arg(long, requires = "native")]
        player_bin: Option<PathBuf>,
        /// Prebuilt aarch64 mobile `libdotzuki_runner_mobile.a`
        #[arg(long, conflicts_with_all = ["web", "native", "wechat_game", "xiaohongshu"])]
        mobile_lib: Option<PathBuf>,
        /// Storage key for the web, WeChat, or Xiaohongshu player
        /// (default: dotzuki-save:<title>) — hosts embedding the export pin
        /// their own key to keep existing players' saves valid
        #[arg(long, conflicts_with_all = ["native", "android", "harmony", "ios"])]
        save_key: Option<String>,
        /// Player language (web defaults to en, WeChat and Xiaohongshu use the client language)
        #[arg(long, value_parser = ["en", "zh"], conflicts_with_all = ["native", "android", "harmony", "ios"])]
        lang: Option<String>,
        /// Export even when DSL validation reports diagnostics
        #[arg(long)]
        force: bool,
    },
    /// Boot a game project and play it (windowed; --headless for CI)
    Run {
        /// Project root containing .dotzuki-editor.json
        dir: PathBuf,
        /// Map to spawn on (overrides the manifest's game.entryMap)
        #[arg(long)]
        map: Option<String>,
        /// UI/script language (@t bilingual text)
        #[arg(long, default_value = "en", value_parser = ["en", "zh"])]
        lang: String,
        /// Run without opening a window (smoke tests, screenshots)
        #[arg(long)]
        headless: bool,
        /// Headless: frames to simulate
        #[arg(long, default_value_t = 120)]
        frames: u32,
        /// Headless: dump the final frame to this PNG
        #[arg(long)]
        screenshot: Option<PathBuf>,
        /// Window scale factor
        #[arg(long, default_value_t = 3)]
        scale: u32,
        /// Hot-reload scenes and the current map as files change on disk
        /// (windowed mode only; ignored with --headless)
        #[arg(long)]
        watch: bool,
        /// Ignore an existing save file and start fresh
        #[arg(long)]
        fresh: bool,
        /// Save file location (default: <project>/.dotzuki-save.json)
        #[arg(long)]
        save_file: Option<PathBuf>,
        /// Headless: also write the save file (windowed runs always save)
        #[arg(long)]
        save: bool,
    },
    /// Convert a Standard MIDI (.mid) file into a dotzuki GB-APU TrackDef JSON
    ImportMidi {
        /// Path to the source .mid file
        input: PathBuf,
        /// Output JSON path (default: <input>.json)
        #[arg(long)]
        out: Option<PathBuf>,
        /// Track id used by playMusic/playSound (default: file stem)
        #[arg(long)]
        id: Option<String>,
        /// Human-readable track display name (default: file stem)
        #[arg(long)]
        name: Option<String>,
    },
}

fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    // Keep stdout 100% pure JSON-RPC in `dotzuki mcp` mode (env_logger writes to
    // stderr, and we quiet default info noise during MCP stdio sessions).
    let default_log = if matches!(cli.command, Commands::Mcp { .. }) {
        "warn"
    } else {
        "info"
    };
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or(default_log)).init();

    match cli.command {
        Commands::New {
            name,
            dir,
            title,
            template,
        } => {
            scaffold::run(&name, dir.as_deref(), title.as_deref(), template.as_deref())?;
        }
        Commands::Check {
            dir,
            rules_only,
            strict,
            json,
        } => {
            if let Some(rules_path) = rules_only {
                check::run_rules_only(&rules_path, json)?;
            } else if let Some(dir) = dir {
                check::run_with_options(&dir, &check::CheckOptions { strict, json })?;
            }
        }
        Commands::Simulate { command } => sim_cmd::run(command)?,
        Commands::Mcp { project } => mcp::run(project)?,
        Commands::Export {
            dir,
            web: _,
            native,
            android,
            harmony,
            wechat_game,
            wechat_runtime,
            xiaohongshu,
            xiaohongshu_runtime,
            appid,
            ios,
            out,
            runner_pkg,
            rebuild_runner,
            player_bin,
            mobile_lib,
            save_key,
            lang,
            force,
        } => {
            if xiaohongshu {
                export_xiaohongshu::run(dir, out, xiaohongshu_runtime, save_key, lang, force)?;
            } else if wechat_game {
                export_wechat::run(export_wechat::WechatExport {
                    dir,
                    out,
                    wechat_runtime,
                    appid,
                    save_key,
                    lang,
                    force,
                })?;
            } else if android {
                export_android::run(&export_android::AndroidExportArgs {
                    dir,
                    out,
                    mobile_lib,
                    force,
                })?;
            } else if harmony {
                export_harmony::run(&export_harmony::HarmonyExportArgs {
                    dir,
                    out,
                    mobile_lib,
                    force,
                })?;
            } else if ios {
                export_ios::run(&export_ios::IosExportArgs {
                    dir,
                    out,
                    mobile_lib,
                    force,
                })?;
            } else if native {
                export_native::run(&export_native::NativeExportArgs {
                    dir,
                    out,
                    player_bin,
                    force,
                })?;
            } else {
                export::run(&export::ExportArgs {
                    dir,
                    out,
                    runner_pkg,
                    rebuild_runner,
                    force,
                    save_key,
                    lang: lang.unwrap_or_else(|| "en".into()),
                })?;
            }
        }
        Commands::Run {
            dir,
            map,
            lang,
            headless,
            frames,
            screenshot,
            scale,
            watch,
            fresh,
            save_file,
            save,
        } => run::run(run::RunArgs {
            dir,
            map,
            lang,
            headless,
            frames,
            screenshot,
            scale,
            watch,
            fresh,
            save_file,
            save,
        })?,
        Commands::ImportMidi {
            input,
            out,
            id,
            name,
        } => {
            midi::run(&midi::MidiImportArgs {
                input,
                out,
                id,
                name,
            })?;
        }
    }
    Ok(())
}
