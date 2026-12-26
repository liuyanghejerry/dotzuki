//! Audio playback for `dotzuki run`: [`RunnerAudio`].
//!
//! Backs the scene commands `PlayMusic` / `PlaySound` / `StopMusic` /
//! `FadeOutMusic`. Track ids are looked up in two libraries, in order:
//!
//! 1. dotzuki-audio [`TrackDef`](dotzuki_audio::format::TrackDef) JSON files
//!    under `<dataRoot>/audio/` (loaded recursively, so the `music/` +
//!    `sfx/` split is a convention, not a rule); the id is the track's
//!    `id` field;
//! 2. — with the `modern-audio` feature — real audio files (`*.wav`,
//!    `*.ogg`, `*.flac`, `*.mp3`) under the same tree; the id is the path
//!    relative to `audio/` without its extension, e.g. `playMusic("music/town")`
//!    plays `data/audio/music/town.ogg`. Such tracks stream through the
//!    dotzuki-audio `modern` mixer (BGM loops, SFX is one-shot), mixed with
//!    the chiptune APU output.
//!
//! Audio is **fully optional**:
//!
//! - no `data/audio/` dir (scaffolded projects) → empty library, every
//!   command is a silent no-op (debug-logged), cpal is never touched;
//! - the cpal output stream is initialised **lazily** — only when the
//!   library is non-empty *and* a play command actually arrives;
//! - no output device (CI / headless) or a stream failure → one warning,
//!   permanent silent mode, the game keeps running;
//! - headless runs pass `allow_device: false` and never init a device.
//!
//! Threading follows `pokered-app`/`wuxia-app`: the emulated APU is shared
//! with cpal's callback thread via a mutex; the callback advances it
//! (`tick_n`) and reads one stereo sample (`mix_sample`) per output frame.
//! The game thread only advances the *sequencer* once per video frame
//! ([`update_frame`](Self::update_frame)) and mutates playback via
//! `play_music`/`play_sound`/`stop_music`/`fade_out_music`.
//!
//! ## PCM render mode (WASM / callback-less hosts)
//!
//! On hosts where cpal has no real output (the browser's Null host), the
//! push model above never runs: there is no callback thread to drive the
//! APU. [`set_pcm_render`](Self::set_pcm_render) switches to a pull model:
//! play commands still create the shared engine (without touching cpal),
//! and the host pulls samples with [`render_samples`](Self::render_samples),
//! feeding them to e.g. a WebAudio `AudioBuffer`. Sample generation is the
//! same `tick_n` + `mix_sample` path the cpal callback uses (plus the
//! modern mixer when enabled), and `update_frame` still advances the
//! sequencer/fade once per video frame, so music, dedup, and fades behave
//! exactly as on native.

#[cfg(feature = "modern-audio")]
use std::collections::BTreeMap;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};

use dotzuki_audio::apu::{Apu, ApuPlaybackState};
use dotzuki_audio::format::TrackDef;
use dotzuki_audio::library::AudioLibrary;
use dotzuki_audio::output::render_apu_stereo_split;
#[cfg(feature = "device-audio")]
use dotzuki_audio::output::CpalOutput;
use dotzuki_audio::sequencer::Sequencer;

#[cfg(feature = "modern-audio")]
use dotzuki_audio::modern::{
    Bus as ModernBus, ModernAudio, MusicHandle as ModernMusicHandle,
    PlayOptions as ModernPlayOptions,
};

use crate::vfs::{join_path, DiskFiles, ProjectFiles};

/// Output rate of the cpal stream (Hz). The GB APU is resampled to this by
/// ticking `CPU_CLOCK_HZ / SAMPLE_RATE` cycles per output sample
/// (`dotzuki_audio::output::render_apu_stereo`).
const SAMPLE_RATE: u32 = dotzuki_audio::SAMPLE_RATE;

/// Full master volume (NR50 per-side range is 0-7).
const FULL_VOLUME: u8 = 7;

/// Video frames between master-volume steps during a fade-out. A fade walks
/// volume 7→0 (8 audible levels), so total ≈ `FADE_STEP_FRAMES * 7` frames
/// (~1.2 s at 60 fps) before the music is cut.
const FADE_STEP_FRAMES: u8 = 10;

/// Music fade-out state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fade {
    None,
    /// Fading out: `counter` frames until the next volume step down.
    Out {
        counter: u8,
        reload: u8,
    },
}

/// Advance a fade by one frame.
///
/// Returns `(next_fade, next_master_volume, completed)`. When `completed` is
/// true the caller should stop the music; the returned volume is reset to
/// full so the next track starts at normal level. Pure, so the state machine
/// is unit-tested without a device.
fn step_fade(fade: Fade, master_volume: u8) -> (Fade, u8, bool) {
    match fade {
        Fade::None => (Fade::None, master_volume, false),
        // Time to step the volume down.
        Fade::Out { counter: 0, reload } => {
            let mv = master_volume.saturating_sub(1);
            if mv == 0 {
                (Fade::None, FULL_VOLUME, true) // faded out — stop, restore volume
            } else {
                (
                    Fade::Out {
                        counter: reload,
                        reload,
                    },
                    mv,
                    false,
                )
            }
        }
        // Still counting down to the next step.
        Fade::Out { counter, reload } => (
            Fade::Out {
                counter: counter - 1,
                reload,
            },
            master_volume,
            false,
        ),
    }
}

/// The APU + sequencer + playback state, shared between the game thread and
/// the audio callback thread behind a single mutex.
struct Engine {
    seq: Sequencer,
    apu: Apu,
    /// Current master volume (0-7), stamped onto NR50 each frame so a fade
    /// takes audible effect and in-stream volume writes don't fight it.
    master_volume: u8,
    fade: Fade,
    /// User BGM volume (`0.0..=1.0`, default `1.0`).
    bgm_volume: f32,
    /// User SFX volume (`0.0..=1.0`, default `1.0`).
    sfx_volume: f32,
    /// The music track currently requested, for dedup (don't restart BGM
    /// every frame / every map re-entry).
    current_music: Option<String>,
    /// Modern file-audio mixer (lazy; `None` until a file track plays).
    #[cfg(feature = "modern-audio")]
    modern: Option<ModernAudio>,
    /// The file-audio track currently requested (dedup like `current_music`).
    #[cfg(feature = "modern-audio")]
    modern_music: Option<String>,
    /// Reusable overlay buffer for the modern mixer (avoids per-callback
    /// allocation in `render_into`).
    #[cfg(feature = "modern-audio")]
    mix_buf: Vec<f32>,
}

/// Stop chiptune music channels on `e.seq` and immediately silence all non-SFX
/// hardware voices on `e.apu`.
fn stop_chip_music(e: &mut Engine) {
    e.seq.stop_music();
    e.seq.silence_non_sfx_channels(&mut e.apu);
}

/// Generate stereo samples from the engine into `data` (interleaved L/R,
/// `SAMPLE_RATE` Hz, normalised to `[-1.0, 1.0]`). Shared by the cpal output
/// callback and [`RunnerAudio::render_samples`] so both paths produce
/// byte-identical audio.
fn render_into(e: &mut Engine, data: &mut [f32]) {
    let sfx_mask = e.seq.active_sfx_mask();
    render_apu_stereo_split(
        &mut e.apu,
        sfx_mask,
        e.bgm_volume,
        e.sfx_volume,
        data,
        SAMPLE_RATE,
    );
    #[cfg(feature = "modern-audio")]
    if let Some(modern) = &mut e.modern {
        e.mix_buf.resize(data.len(), 0.0);
        e.mix_buf.fill(0.0);
        modern.render_into(&mut e.mix_buf);
        for (out, modern_s) in data.iter_mut().zip(e.mix_buf.iter()) {
            *out += *modern_s;
        }
    }
}

/// Advance the music/SFX sequencer one video frame and step any active fade.
/// Sample *generation* happens separately (cpal callback or `render_samples`).
fn update_engine_frame(e: &mut Engine) {
    // Advance the fade (if any) before the sequencer runs.
    let (fade, mv, completed) = step_fade(e.fade, e.master_volume);
    e.fade = fade;
    e.master_volume = mv;
    if completed {
        e.seq.stop_music();
        e.current_music = None;
    }

    #[cfg(feature = "modern-audio")]
    {
        // A completed chiptune fade also stops modern file music (fades are
        // issued per-kind by the runner, but a fade that completed here
        // means the caller wanted silence).
        if completed {
            if let Some(modern) = &mut e.modern {
                modern.stop_music(None);
            }
            e.modern_music = None;
        }
    }

    // Advance the sequencer, then stamp master volume onto NR50 (bits
    // 6-4 = left, 2-0 = right) so the fade is audible and outlives
    // in-stream writes.
    let Engine {
        seq,
        apu,
        master_volume,
        ..
    } = e;
    seq.update_frame(apu);
    let v = *master_volume & 0x07;
    apu.write_register(0xFF24, (v << 4) | v);
}

/// Create the shared engine: a powered-on APU plus a fresh sequencer.
fn new_engine_with_volumes(bgm_volume: f32, sfx_volume: f32) -> Arc<Mutex<Engine>> {
    let mut apu = Apu::new();
    apu.write_register(0xFF26, 0x80); // NR52: power on (else register writes are ignored)
    Arc::new(Mutex::new(Engine {
        seq: Sequencer::new(),
        apu,
        master_volume: FULL_VOLUME,
        fade: Fade::None,
        bgm_volume,
        sfx_volume,
        current_music: None,
        #[cfg(feature = "modern-audio")]
        modern: None,
        #[cfg(feature = "modern-audio")]
        modern_music: None,
        #[cfg(feature = "modern-audio")]
        mix_buf: Vec::new(),
    }))
}

/// Open the default output device and start streaming from `engine`. Returns
/// the live output (kept alive for the lifetime of playback; dropping it
/// stops the stream), or `None` when no device is available or the stream
/// cannot be built.
#[cfg(feature = "device-audio")]
fn open_stream(engine: Arc<Mutex<Engine>>) -> Option<CpalOutput> {
    CpalOutput::new(move |data: &mut [f32], _sample_rate: u32| {
        let mut e = engine.lock().unwrap();
        render_into(&mut e, data);
    })
}

/// A file-backed audio track (loaded into memory as compressed bytes; the
/// decoder streams them, so PCM is never fully materialised).
#[cfg(feature = "modern-audio")]
struct FileTrack {
    bytes: Vec<u8>,
    ext: String,
}

/// Saved BGM state pushed before entering a temporary audio context (such as
/// a battle + victory fanfare) and restored on exit.
struct SavedBgm {
    requested_music: Option<String>,
    chip_music: Option<String>,
    seq_snapshot: Option<Sequencer>,
    apu_snapshot: Option<ApuPlaybackState>,
    push_sfx_mask: u8,
    #[cfg(feature = "modern-audio")]
    modern_music: Option<String>,
    #[cfg(feature = "modern-audio")]
    modern_handle: Option<ModernMusicHandle>,
}

/// Audio for a [`crate::game::RunnerGame`]: an [`AudioLibrary`] plus a lazily
/// initialised engine, driven either by a cpal output stream (native) or by
/// PCM pull-rendering (WASM). Silent by default; every method is a safe
/// no-op in silent mode.
pub struct RunnerAudio {
    library: AudioLibrary,
    /// File-audio tracks keyed by their extension-stripped `audio/`-relative
    /// path (e.g. `"music/town"`), only with the `modern-audio` feature.
    #[cfg(feature = "modern-audio")]
    file_tracks: BTreeMap<String, FileTrack>,
    /// Optional loop-start overrides in seconds (`track_id` → `loop_start_secs`),
    /// loaded from `data/audio/loops.json` and `<track>.meta.json`.
    loop_points: HashMap<String, f64>,
    /// User BGM bus volume (`0.0..=1.0`, default `1.0`).
    bgm_volume: f32,
    /// User SFX bus volume (`0.0..=1.0`, default `1.0`).
    sfx_volume: f32,
    /// Logical active music track id (updated even in headless mode without a
    /// live audio output device so BGM dedup & save/restore remain testable).
    requested_music: Option<String>,
    /// Most recent one-shot SFX track id triggered.
    last_sfx: Option<String>,
    /// Stack of saved BGM states (e.g. overworld BGM suspended during battle).
    bgm_stack: Vec<SavedBgm>,
    /// `false` on headless runs — never open a device.
    allow_device: bool,
    /// PCM pull-render mode: play commands create the engine without a
    /// device, and the host pulls samples via [`render_samples`](Self::render_samples).
    pcm_render: bool,
    /// The shared engine; `None` until the first play command. Created
    /// together with the cpal stream on native, stand-alone in PCM mode.
    engine: Option<Arc<Mutex<Engine>>>,
    /// The live cpal output, kept alive for the lifetime of playback;
    /// dropping it stops the stream. Always `None` in PCM/headless mode.
    #[cfg(feature = "device-audio")]
    stream: Option<CpalOutput>,
    /// Set once an init attempt failed: don't retry, stay silent.
    init_failed: bool,
    /// Track ids already warned about (unknown ids warn once each).
    warned_ids: HashSet<String>,
}

impl RunnerAudio {
    /// Load every track under `<data_root>/audio/` (recursively) from disk.
    /// Convenience for [`from_files`](Self::from_files) over a [`DiskFiles`]
    /// rooted at `data_root`.
    pub fn new(data_root: &Path, allow_device: bool) -> Self {
        Self::from_files(&DiskFiles::new(data_root), "", allow_device)
    }

    /// VFS form of [`new`](Self::new): load every track under
    /// `<data_root_rel>/audio/` (recursively). A missing directory or an
    /// unloadable library yields an empty library — silent mode, not an
    /// error.
    pub fn from_files(files: &dyn ProjectFiles, data_root_rel: &str, allow_device: bool) -> Self {
        Self::from_files_with_dir(files, data_root_rel, "audio", allow_device)
    }

    /// VFS form of [`from_files`](Self::from_files) honoring a custom
    /// `audio_dir_rel` under `data_root_rel` (from `manifest.audio_dir_rel()`).
    pub fn from_files_with_dir(
        files: &dyn ProjectFiles,
        data_root_rel: &str,
        audio_dir_rel: &str,
        allow_device: bool,
    ) -> Self {
        let clean_root = join_path("", data_root_rel);
        let prefix = join_path(&clean_root, audio_dir_rel);
        let library = load_library(files, &prefix).unwrap_or_else(|e| {
            log::warn!("audio: failed to load {prefix}: {e:#}");
            AudioLibrary::new()
        });
        if !library.is_empty() {
            log::info!("audio: loaded {} track(s) from {prefix}", library.len());
        }
        #[cfg(feature = "modern-audio")]
        let file_tracks = load_file_tracks(files, &prefix).unwrap_or_else(|e| {
            log::warn!("audio: failed to load file tracks from {prefix}: {e:#}");
            BTreeMap::new()
        });
        #[cfg(feature = "modern-audio")]
        if !file_tracks.is_empty() {
            log::info!(
                "audio: loaded {} file track(s) from {prefix}",
                file_tracks.len()
            );
        }
        let loop_points = load_loop_points(files, &prefix);
        Self {
            library,
            #[cfg(feature = "modern-audio")]
            file_tracks,
            loop_points,
            bgm_volume: 1.0,
            sfx_volume: 1.0,
            requested_music: None,
            last_sfx: None,
            bgm_stack: Vec::new(),
            allow_device,
            pcm_render: false,
            engine: None,
            #[cfg(feature = "device-audio")]
            stream: None,
            init_failed: false,
            warned_ids: HashSet::new(),
        }
    }

    /// Whether no chiptune or audio-file tracks were loaded for this project.
    #[inline]
    pub fn is_empty(&self) -> bool {
        #[cfg(feature = "modern-audio")]
        if !self.file_tracks.is_empty() {
            return false;
        }
        self.library.is_empty()
    }

    /// Logical BGM track id currently playing (if any).
    pub fn current_music_id(&self) -> Option<&str> {
        self.requested_music.as_deref()
    }

    /// Most recently triggered SFX track id (if any).
    pub fn last_played_sfx(&self) -> Option<&str> {
        self.last_sfx.as_deref()
    }

    /// Current BGM bus volume (`0.0..=1.0`).
    pub fn bgm_volume(&self) -> f32 {
        self.bgm_volume
    }

    /// Set BGM bus volume (`0.0..=1.0`).
    pub fn set_bgm_volume(&mut self, volume: f32) {
        let vol = volume.clamp(0.0, 1.0);
        self.bgm_volume = vol;
        if let Some(engine) = &self.engine {
            let mut e = engine.lock().unwrap();
            e.bgm_volume = vol;
            #[cfg(feature = "modern-audio")]
            if let Some(modern) = &mut e.modern {
                modern.set_bus_volume(ModernBus::Bgm, vol);
            }
        }
    }

    /// Current SFX bus volume (`0.0..=1.0`).
    pub fn sfx_volume(&self) -> f32 {
        self.sfx_volume
    }

    /// Set SFX bus volume (`0.0..=1.0`).
    pub fn set_sfx_volume(&mut self, volume: f32) {
        let vol = volume.clamp(0.0, 1.0);
        self.sfx_volume = vol;
        if let Some(engine) = &self.engine {
            let mut e = engine.lock().unwrap();
            e.sfx_volume = vol;
            #[cfg(feature = "modern-audio")]
            if let Some(modern) = &mut e.modern {
                modern.set_bus_volume(ModernBus::Sfx, vol);
            }
        }
    }

    /// Configured loop-start point (in seconds) for `id`, if any.
    pub fn loop_point(&self, id: &str) -> Option<f64> {
        self.loop_points.get(id).copied()
    }

    /// Register or override a loop-start point (in seconds) for `id`.
    pub fn set_loop_point(&mut self, id: impl Into<String>, secs: f64) {
        if secs >= 0.0 && secs.is_finite() {
            self.loop_points.insert(id.into(), secs);
        }
    }

    /// Suspend and push the current BGM state so temporary music (e.g. battle
    /// BGM + victory fanfare) can take over and later resume seamlessly via
    /// [`pop_bgm_state`](Self::pop_bgm_state).
    pub fn push_bgm_state(&mut self) {
        let requested_music = self.requested_music.take();
        if let Some(engine) = &self.engine {
            let mut e = engine.lock().unwrap();
            let chip_music = e.current_music.take();
            let seq_snapshot = chip_music.as_ref().map(|_| e.seq.clone());
            let apu_snapshot = chip_music.as_ref().map(|_| e.apu.playback_state());
            let push_sfx_mask = e.seq.active_sfx_mask();
            if chip_music.is_some() {
                stop_chip_music(&mut e);
            }
            e.fade = Fade::None;
            e.master_volume = FULL_VOLUME;
            let v = FULL_VOLUME & 0x07;
            e.apu.write_register(0xFF24, (v << 4) | v);
            #[cfg(feature = "modern-audio")]
            let (modern_music, modern_handle) = {
                let handle = e.modern.as_mut().and_then(ModernAudio::pause_music);
                (e.modern_music.take(), handle)
            };
            self.bgm_stack.push(SavedBgm {
                requested_music,
                chip_music,
                seq_snapshot,
                apu_snapshot,
                push_sfx_mask,
                #[cfg(feature = "modern-audio")]
                modern_music,
                #[cfg(feature = "modern-audio")]
                modern_handle,
            });
        } else {
            self.bgm_stack.push(SavedBgm {
                requested_music,
                chip_music: None,
                seq_snapshot: None,
                apu_snapshot: None,
                push_sfx_mask: 0,
                #[cfg(feature = "modern-audio")]
                modern_music: None,
                #[cfg(feature = "modern-audio")]
                modern_handle: None,
            });
        }
    }

    /// Pop and resume the most recently pushed BGM state, stopping any
    /// temporary BGM currently playing.
    pub fn pop_bgm_state(&mut self) {
        let Some(saved) = self.bgm_stack.pop() else {
            return;
        };
        if let Some(engine) = &self.engine {
            #[cfg_attr(not(feature = "modern-audio"), allow(unused_mut))]
            let mut fallback_play: Option<String> = None;
            {
                let mut e = engine.lock().unwrap();
                let live_sfx_mask = e.seq.active_sfx_mask();
                stop_chip_music(&mut e);
                e.current_music = None;
                e.fade = Fade::None;
                e.master_volume = FULL_VOLUME;
                let v = FULL_VOLUME & 0x07;
                e.apu.write_register(0xFF24, (v << 4) | v);
                #[cfg(feature = "modern-audio")]
                {
                    if let Some(modern) = &mut e.modern {
                        modern.stop_music(None);
                    }
                    e.modern_music = None;
                }

                if let (Some(id), Some(snap)) = (saved.chip_music, saved.seq_snapshot) {
                    e.seq.restore_music_from(&snap);
                    let non_live_sfx = (!live_sfx_mask) & 0x0F;
                    if let Some(apu_snap) = saved.apu_snapshot {
                        let direct_mask = non_live_sfx & !saved.push_sfx_mask;
                        let rebuild_mask = non_live_sfx & saved.push_sfx_mask;
                        e.apu.restore_channels_masked(&apu_snap, direct_mask);
                        if rebuild_mask != 0 {
                            let Engine { seq, apu, .. } = &mut *e;
                            seq.rebuild_music_channels_on_apu(apu, rebuild_mask);
                        }
                    } else {
                        let Engine { seq, apu, .. } = &mut *e;
                        seq.rebuild_music_channels_on_apu(apu, non_live_sfx);
                    }
                    e.current_music = Some(id.clone());
                    self.requested_music = Some(id);
                    return;
                }
                #[cfg(feature = "modern-audio")]
                if let Some(id) = saved.modern_music {
                    if let (Some(modern), Some(handle)) = (&mut e.modern, saved.modern_handle) {
                        if modern.resume_music(handle, None) {
                            e.modern_music = Some(id.clone());
                            self.requested_music = Some(id);
                            return;
                        }
                    }
                    fallback_play = Some(id);
                }
            }
            if let Some(id) = fallback_play.or(saved.requested_music) {
                self.play_music(&id);
            } else {
                self.requested_music = None;
            }
            return;
        }
        self.requested_music = saved.requested_music;
    }

    /// Discard all suspended BGM states on `bgm_stack`, permanently stopping
    /// any detached paused modern-audio handles so mid-battle save imports /
    /// loads never leak paused voices in the mixer.
    pub fn clear_bgm_stack(&mut self) {
        if self.bgm_stack.is_empty() {
            return;
        }
        let drained: Vec<SavedBgm> = self.bgm_stack.drain(..).collect();
        #[cfg(feature = "modern-audio")]
        if let Some(engine) = &self.engine {
            let mut e = engine.lock().unwrap();
            if let Some(modern) = &mut e.modern {
                for saved in drained {
                    if let Some(handle) = saved.modern_handle {
                        modern.drop_paused_music(handle);
                    }
                }
            }
        }
        #[cfg(not(feature = "modern-audio"))]
        let _ = drained;
    }

    /// Update the suspended overworld BGM on top of `bgm_stack` when the
    /// underlying map's music changes during an active battle hot-reload,
    /// disposing any stale paused handle so `pop_bgm_state` transitions cleanly
    /// to `next_track` (or silence when `None`) when the battle concludes.
    pub fn replace_top_suspended_bgm(&mut self, next_track: Option<String>) {
        let Some(top) = self.bgm_stack.last_mut() else {
            return;
        };
        if top.requested_music == next_track {
            return;
        }
        top.requested_music = next_track;
        top.chip_music = None;
        top.seq_snapshot = None;
        top.apu_snapshot = None;
        #[cfg(feature = "modern-audio")]
        {
            top.modern_music = None;
            if let Some(handle) = top.modern_handle.take() {
                if let Some(engine) = &self.engine {
                    let mut e = engine.lock().unwrap();
                    if let Some(modern) = &mut e.modern {
                        modern.drop_paused_music(handle);
                    }
                }
            }
        }
    }

    /// Number of suspended BGM states currently held on `bgm_stack` (test/debug introspection).
    pub fn suspended_bgm_depth(&self) -> usize {
        self.bgm_stack.len()
    }

    /// Number of unfinished modern-audio voices in the mixer, including paused
    /// detached BGM handles (test/debug introspection).
    pub fn modern_active_voices(&self) -> usize {
        #[cfg(feature = "modern-audio")]
        {
            self.engine
                .as_ref()
                .and_then(|eng| {
                    eng.lock()
                        .unwrap()
                        .modern
                        .as_ref()
                        .map(ModernAudio::active_voices)
                })
                .unwrap_or(0)
        }
        #[cfg(not(feature = "modern-audio"))]
        {
            0
        }
    }

    /// Number of loaded JSON tracks (0 ⇒ every command is a silent no-op).
    pub fn track_count(&self) -> usize {
        self.library.len()
    }

    /// Whether a track with this id exists in either library (JSON first,
    /// then files, when the `modern-audio` feature is on).
    pub fn has_track(&self, id: &str) -> bool {
        self.library.get(id).is_some() || {
            #[cfg(feature = "modern-audio")]
            {
                self.file_tracks.contains_key(id)
            }
            #[cfg(not(feature = "modern-audio"))]
            {
                false
            }
        }
    }

    /// Whether the cpal output stream is live (test/debug introspection).
    pub fn has_output(&self) -> bool {
        #[cfg(feature = "device-audio")]
        {
            self.stream.is_some()
        }
        #[cfg(not(feature = "device-audio"))]
        {
            false
        }
    }

    /// Switch PCM pull-render mode on/off (see the module docs). In PCM mode
    /// play commands create the engine even with no usable output device —
    /// cpal is never touched — and the host pulls samples via
    /// [`render_samples`](Self::render_samples). Off by default (native).
    pub fn set_pcm_render(&mut self, on: bool) {
        self.pcm_render = on;
    }

    /// Render `frames` stereo PCM frames from the engine: interleaved L/R
    /// `f32` samples (length `2 * frames`) at 44100 Hz, normalised exactly
    /// like the cpal callback. Returns an empty `Vec` when no engine exists
    /// yet (silent mode, or no play command has arrived).
    ///
    /// Each call advances the APU — call this instead of (never in addition
    /// to) a live output stream, and advance the sequencer with
    /// [`update_frame`](Self::update_frame) once per video frame as usual.
    pub fn render_samples(&mut self, frames: usize) -> Vec<f32> {
        let mut samples = Vec::new();
        self.append_samples(frames, &mut samples);
        samples
    }

    /// Append frames to a reusable host queue. Audio startup determines when the first samples are appended.
    pub fn append_samples(&mut self, frames: usize, samples: &mut Vec<f32>) {
        let Some(engine) = &self.engine else { return };
        let start = samples.len();
        samples.resize(start + 2 * frames, 0.0);
        render_into(&mut engine.lock().unwrap(), &mut samples[start..]);
    }

    /// Fill caller-owned interleaved stereo PCM and return the number of samples
    /// rendered. Silence before engine startup and an unpaired tail are zeroed.
    pub fn render_samples_into(&mut self, out: &mut [f32]) -> usize {
        let Some(engine) = &self.engine else {
            out.fill(0.0);
            return 0;
        };
        let len = out.len() / 2 * 2;
        render_into(&mut engine.lock().unwrap(), &mut out[..len]);
        out[len..].fill(0.0);
        len
    }

    /// The shared engine, lazily initialised on first use. Returns `None`
    /// (staying silent) when every library is empty or — outside PCM mode —
    /// the device is disallowed or init has failed before; an init failure
    /// is warned about once. On native the engine and the cpal stream are
    /// created together; in PCM mode the engine stands alone.
    fn engine(&mut self) -> Option<Arc<Mutex<Engine>>> {
        if let Some(engine) = &self.engine {
            return Some(Arc::clone(engine));
        }
        if self.library.is_empty() && {
            #[cfg(feature = "modern-audio")]
            {
                self.file_tracks.is_empty()
            }
            #[cfg(not(feature = "modern-audio"))]
            {
                true
            }
        } {
            return None;
        }
        if self.pcm_render {
            log::info!("audio: pcm render mode — engine started without an output device");
            let engine = new_engine_with_volumes(self.bgm_volume, self.sfx_volume);
            self.engine = Some(Arc::clone(&engine));
            return Some(engine);
        }
        if !self.allow_device || self.init_failed {
            return None;
        }
        #[cfg(feature = "device-audio")]
        {
            let engine = new_engine_with_volumes(self.bgm_volume, self.sfx_volume);
            match open_stream(Arc::clone(&engine)) {
                Some(stream) => {
                    log::info!("audio: output stream started");
                    self.stream = Some(stream);
                    self.engine = Some(Arc::clone(&engine));
                    Some(engine)
                }
                None => {
                    log::warn!("audio: no output device — sound disabled, continuing silent");
                    self.init_failed = true;
                    None
                }
            }
        }
        #[cfg(not(feature = "device-audio"))]
        {
            log::warn!("audio: device output backend is disabled — use PCM render mode");
            self.init_failed = true;
            None
        }
    }

    /// Warn about an unknown track id, once per id.
    fn warn_unknown(&mut self, kind: &str, id: &str) {
        if self.warned_ids.insert(id.to_string()) {
            log::warn!("audio: no {kind} track '{id}'");
        }
    }

    /// Advance the sequencer one video frame (called from
    /// [`RunnerGame::update`](crate::game::RunnerGame::update)); a no-op in
    /// silent mode. Runs against the engine, so the sequencer and fades
    /// advance in PCM render mode too.
    pub fn update_frame(&mut self) {
        if let Some(engine) = &self.engine {
            let mut e = engine.lock().unwrap();
            update_engine_frame(&mut e);
            let still_playing = e.current_music.is_some() || {
                #[cfg(feature = "modern-audio")]
                {
                    e.modern_music.is_some()
                }
                #[cfg(not(feature = "modern-audio"))]
                {
                    false
                }
            };
            if !still_playing {
                self.requested_music = None;
            }
        }
    }

    /// Start a background-music track by id. No-op if that track is already
    /// the active BGM (re-entering a map doesn't restart its theme). Cancels
    /// any in-progress fade and restores full volume.
    ///
    /// JSON [`TrackDef`] tracks take precedence; with the `modern-audio`
    /// feature, ids that match a file track (extension-stripped
    /// `audio/`-relative path) play as looping streamed audio instead.
    pub fn play_music(&mut self, id: &str) {
        if !self.has_track(id) {
            self.warn_unknown("music", id);
            return;
        }
        if self.requested_music.as_deref() == Some(id) && self.engine.is_none() {
            return;
        }
        self.requested_music = Some(id.to_string());
        let bgm_vol = self.bgm_volume;
        let sfx_vol = self.sfx_volume;
        #[cfg(feature = "modern-audio")]
        let loop_start = self.loop_points.get(id).copied();
        let Some(engine) = self.engine() else {
            return;
        };
        let mut e = engine.lock().unwrap();
        if self.library.get(id).is_some() {
            if e.current_music.as_deref() == Some(id) {
                return;
            }
            #[cfg(feature = "modern-audio")]
            {
                if let Some(modern) = &mut e.modern {
                    modern.stop_music(None);
                }
                e.modern_music = None;
            }
            e.current_music = Some(id.to_string());
            e.fade = Fade::None;
            e.master_volume = FULL_VOLUME;
            // Existence was checked above; play() only fails on an unknown id.
            self.library.play(&mut e.seq, id);
            return;
        }
        #[cfg(feature = "modern-audio")]
        {
            if e.modern_music.as_deref() == Some(id) {
                return;
            }
            let Some(track) = self.file_tracks.get(id) else {
                return;
            };
            // Replacing a JSON BGM? Stop the chiptune side too, so a single
            // music command owns the music slot.
            stop_chip_music(&mut e);
            e.current_music = None;
            let modern = e.modern.get_or_insert_with(|| {
                let mut m = ModernAudio::new(SAMPLE_RATE);
                m.set_bus_volume(ModernBus::Bgm, bgm_vol);
                m.set_bus_volume(ModernBus::Sfx, sfx_vol);
                m
            });
            let opts = ModernPlayOptions {
                loop_start,
                ..ModernPlayOptions::default()
            };
            if modern
                .play_music_bytes(track.bytes.clone(), Some(&track.ext), opts)
                .is_ok()
            {
                e.modern_music = Some(id.to_string());
            } else {
                log::warn!("audio: failed to decode music track '{id}'");
            }
        }
        #[cfg(not(feature = "modern-audio"))]
        {
            let _ = (bgm_vol, sfx_vol);
            log::warn!("audio: music track '{id}' exists but modern-audio is not enabled");
        }
    }

    /// Play a one-shot sound effect by id (always retriggers). JSON tracks
    /// take precedence; file tracks play as one-shots on the SFX bus.
    pub fn play_sound(&mut self, id: &str) {
        if !self.has_track(id) {
            self.warn_unknown("sfx", id);
            return;
        }
        self.last_sfx = Some(id.to_string());
        if self.sfx_volume <= 0.0 {
            return;
        }
        let bgm_vol = self.bgm_volume;
        let sfx_vol = self.sfx_volume;
        let Some(engine) = self.engine() else {
            return;
        };
        let mut e = engine.lock().unwrap();
        if self.library.get(id).is_some() {
            self.library.play(&mut e.seq, id);
            return;
        }
        #[cfg(feature = "modern-audio")]
        {
            let Some(track) = self.file_tracks.get(id) else {
                return;
            };
            let modern = e.modern.get_or_insert_with(|| {
                let mut m = ModernAudio::new(SAMPLE_RATE);
                m.set_bus_volume(ModernBus::Bgm, bgm_vol);
                m.set_bus_volume(ModernBus::Sfx, sfx_vol);
                m
            });
            if modern
                .play_sfx_bytes(
                    track.bytes.clone(),
                    Some(&track.ext),
                    ModernPlayOptions::default(),
                )
                .is_err()
            {
                log::warn!("audio: failed to decode sfx track '{id}'");
            }
        }
        #[cfg(not(feature = "modern-audio"))]
        {
            let _ = (bgm_vol, sfx_vol);
            log::warn!("audio: sfx track '{id}' exists but modern-audio is not enabled");
        }
    }

    /// Stop all background music immediately (chiptune and file audio).
    pub fn stop_music(&mut self) {
        self.requested_music = None;
        let Some(engine) = &self.engine else {
            return;
        };
        let mut e = engine.lock().unwrap();
        stop_chip_music(&mut e);
        e.fade = Fade::None;
        e.master_volume = FULL_VOLUME;
        e.current_music = None;
        #[cfg(feature = "modern-audio")]
        {
            if let Some(modern) = &mut e.modern {
                modern.stop_music(None);
            }
            e.modern_music = None;
        }
    }

    /// Begin fading the current music out to silence, then stop it. No-op if
    /// no music is playing or a fade is already under way. Fades whichever
    /// kind of music is actually playing (chiptune fades through the APU
    /// master volume; file music fades through the modern mixer).
    pub fn fade_out_music(&mut self) {
        if self.engine.is_none() {
            self.requested_music = None;
            return;
        }
        let Some(engine) = &self.engine else {
            return;
        };
        let mut e = engine.lock().unwrap();
        #[cfg(feature = "modern-audio")]
        if e.modern_music.is_some() {
            if let Some(modern) = &mut e.modern {
                modern.stop_music(Some(MODERN_FADE_SECS));
            }
            e.modern_music = None;
            self.requested_music = None;
            return;
        }
        if e.current_music.is_none() || matches!(e.fade, Fade::Out { .. }) {
            return;
        }
        e.fade = Fade::Out {
            counter: FADE_STEP_FRAMES,
            reload: FADE_STEP_FRAMES,
        };
    }
}

/// Fade-out duration for modern file music (≈ the chiptune fade's ~1.2 s).
#[cfg(feature = "modern-audio")]
const MODERN_FADE_SECS: f32 = 1.2;

/// Shared classification of an audio-root-relative asset path (e.g.
/// `"music/town.OGG"` or `"loops.json"`), used identically by [`RunnerAudio`]
/// and `dotzuki check` so validation and runtime discovery never diverge on
/// extension casing or reserved metadata files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AudioAssetKind {
    /// Root `loops.json` or per-track `*.meta.json` sidecar (not a playable track).
    Reserved,
    /// Chiptune `TrackDef` JSON file (`*.json`, case-insensitive).
    ChiptuneJson,
    /// Playable modern audio file (`wav` / `ogg` / `flac` / `mp3`, case-insensitive)
    /// with its extension-stripped relative `track_id` and normalized lowercase `ext`.
    ModernTrack { track_id: String, ext: String },
    /// Any unrelated file under the audio directory.
    Other,
}

fn strip_ascii_suffix_ignore_case<'a>(s: &'a str, suffix: &str) -> Option<&'a str> {
    let split = s.len().checked_sub(suffix.len())?;
    let tail = s.as_bytes().get(split..)?;
    if tail.eq_ignore_ascii_case(suffix.as_bytes()) {
        s.get(..split)
    } else {
        None
    }
}

/// Classify an audio-directory-relative POSIX path (`rel_path`).
pub fn classify_audio_asset_path(rel_path: &str) -> AudioAssetKind {
    let rel = rel_path.trim_matches('/');
    if rel.is_empty() {
        return AudioAssetKind::Other;
    }
    if !rel.contains('/') && rel.eq_ignore_ascii_case("loops.json") {
        return AudioAssetKind::Reserved;
    }
    let file_name = rel.rsplit('/').next().unwrap_or(rel);
    if let Some(stem) = strip_ascii_suffix_ignore_case(file_name, ".meta.json") {
        return if stem.is_empty() {
            AudioAssetKind::Other
        } else {
            AudioAssetKind::Reserved
        };
    }
    let Some((file_stem, raw_ext)) = file_name.rsplit_once('.') else {
        return AudioAssetKind::Other;
    };
    if file_stem.is_empty() {
        return AudioAssetKind::Other;
    }
    if raw_ext.eq_ignore_ascii_case("json") {
        return AudioAssetKind::ChiptuneJson;
    }
    let lower_ext = raw_ext.to_ascii_lowercase();
    if matches!(lower_ext.as_str(), "wav" | "ogg" | "flac" | "mp3") {
        let strip_len = raw_ext.len() + 1;
        let track_id = rel[..rel.len() - strip_len].to_string();
        if !track_id.is_empty() {
            return AudioAssetKind::ModernTrack {
                track_id,
                ext: lower_ext,
            };
        }
    }
    AudioAssetKind::Other
}

fn audio_rel_path<'a>(path: &'a str, prefix: &str) -> &'a str {
    if prefix.is_empty() {
        path.trim_start_matches('/')
    } else {
        path.strip_prefix(prefix)
            .and_then(|rest| rest.strip_prefix('/'))
            .unwrap_or(path)
    }
}

/// Parse and validate a chiptune [`TrackDef`] JSON payload, returning its
/// non-empty track `id` when valid at runtime.
pub fn parse_chiptune_track_id(bytes: &[u8]) -> Result<String, String> {
    let track: TrackDef = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    if track.id.trim().is_empty() {
        return Err("track 'id' must not be empty".to_string());
    }
    Ok(track.id)
}

/// Load every `*.json` track under `prefix` (recursively) through the VFS
/// into an [`AudioLibrary`] — the [`ProjectFiles`] counterpart of
/// `AudioLibrary::load_dir`. A missing prefix yields an empty library; a
/// track that fails to parse aborts the whole load with an error naming the
/// file (same bar as the disk loader).
fn load_library(files: &dyn ProjectFiles, prefix: &str) -> anyhow::Result<AudioLibrary> {
    let mut lib = AudioLibrary::new();
    for path in files.list(prefix) {
        let rel = audio_rel_path(&path, prefix);
        if classify_audio_asset_path(rel) != AudioAssetKind::ChiptuneJson {
            continue;
        }
        let bytes = files.read_bytes(&path)?;
        let track: TrackDef =
            serde_json::from_slice(&bytes).map_err(|e| anyhow::anyhow!("{path}: {e}"))?;
        if track.id.trim().is_empty() {
            anyhow::bail!("{path}: track 'id' must not be empty");
        }
        lib.insert(track);
    }
    Ok(lib)
}

/// Load optional loop-start overrides (in seconds) from `<prefix>/loops.json`
/// (`{ "music/town": 2.5 }` or `{ "music/town": { "loopStart": 2.5 } }`) and
/// per-track `<track>.meta.json` sidecars (`{ "loopStart": 2.5 }`).
fn load_loop_points(files: &dyn ProjectFiles, prefix: &str) -> HashMap<String, f64> {
    let mut out = HashMap::new();
    let all_paths = files.list(prefix);
    let root_loops = all_paths.iter().find(|p| {
        let rel = audio_rel_path(p, prefix);
        !rel.contains('/') && rel.eq_ignore_ascii_case("loops.json")
    });
    if let Some(loops_path) = root_loops {
        if let Ok(bytes) = files.read_bytes(loops_path) {
            if let Ok(serde_json::Value::Object(map)) = serde_json::from_slice(&bytes) {
                for (k, v) in map {
                    let secs = v
                        .as_f64()
                        .or_else(|| v.get("loopStart").and_then(serde_json::Value::as_f64))
                        .or_else(|| v.get("loop_start").and_then(serde_json::Value::as_f64));
                    if let Some(s) = secs.filter(|s| *s >= 0.0 && s.is_finite()) {
                        out.insert(k, s);
                    }
                }
            }
        }
    }
    for path in all_paths {
        let rel = audio_rel_path(&path, prefix);
        let Some(raw_stem) = strip_ascii_suffix_ignore_case(rel, ".meta.json")
            .filter(|stem| !stem.is_empty() && !stem.ends_with('/'))
        else {
            continue;
        };
        let Ok(bytes) = files.read_bytes(&path) else {
            continue;
        };
        let Ok(val) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            continue;
        };
        let secs = val
            .get("loopStart")
            .or_else(|| val.get("loop_start"))
            .and_then(serde_json::Value::as_f64);
        if let Some(s) = secs.filter(|s| *s >= 0.0 && s.is_finite()) {
            let mut id = raw_stem.to_string();
            for ext in [".ogg", ".wav", ".flac", ".mp3"] {
                if let Some(stripped) =
                    strip_ascii_suffix_ignore_case(&id, ext).filter(|stem| !stem.is_empty())
                {
                    id = stripped.to_string();
                    break;
                }
            }
            out.insert(id, s);
        }
    }
    out
}

/// Load every playable audio file under `prefix` (recursively) through the
/// VFS. Track ids are the extension-stripped `prefix`-relative path, e.g.
/// `"data/audio/music/town.OGG"` → `"music/town"`.
#[cfg(feature = "modern-audio")]
fn load_file_tracks(
    files: &dyn ProjectFiles,
    prefix: &str,
) -> anyhow::Result<BTreeMap<String, FileTrack>> {
    let mut out = BTreeMap::new();
    for path in files.list(prefix) {
        let rel = audio_rel_path(&path, prefix);
        let AudioAssetKind::ModernTrack { track_id, ext } = classify_audio_asset_path(rel) else {
            continue;
        };
        let bytes = files.read(&path)?;
        out.insert(track_id, FileTrack { bytes, ext });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vfs::MemoryFiles;

    /// A minimal valid music track (dotzuki-audio `TrackDef` JSON).
    const THEME_JSON: &str = include_str!("../tests/fixtures/theme.json");

    /// A `RunnerAudio` in PCM render mode with a one-track library and no
    /// device access — the WASM shell setup.
    fn pcm_audio() -> RunnerAudio {
        let track: TrackDef = serde_json::from_str(THEME_JSON).unwrap();
        let mut library = AudioLibrary::new();
        library.insert(track);
        RunnerAudio {
            library,
            #[cfg(feature = "modern-audio")]
            file_tracks: BTreeMap::new(),
            loop_points: HashMap::new(),
            bgm_volume: 1.0,
            sfx_volume: 1.0,
            requested_music: None,
            last_sfx: None,
            bgm_stack: Vec::new(),
            allow_device: false,
            pcm_render: true,
            engine: None,
            #[cfg(feature = "device-audio")]
            stream: None,
            init_failed: false,
            warned_ids: HashSet::new(),
        }
    }

    #[test]
    fn fade_none_is_inert() {
        assert_eq!(step_fade(Fade::None, 5), (Fade::None, 5, false));
    }

    #[test]
    fn fade_counts_down_then_steps_volume() {
        // reload 2: counter 2 → 1 → 0 (holds volume), then the 0 tick steps it.
        let (f, v, done) = step_fade(
            Fade::Out {
                counter: 2,
                reload: 2,
            },
            7,
        );
        assert_eq!(
            (f, v, done),
            (
                Fade::Out {
                    counter: 1,
                    reload: 2
                },
                7,
                false
            )
        );
        let (f, v, done) = step_fade(f, v);
        assert_eq!(
            (f, v, done),
            (
                Fade::Out {
                    counter: 0,
                    reload: 2
                },
                7,
                false
            )
        );
        let (f, v, done) = step_fade(f, v);
        assert_eq!(
            (f, v, done),
            (
                Fade::Out {
                    counter: 2,
                    reload: 2
                },
                6,
                false
            )
        );
    }

    #[test]
    fn fade_completes_and_restores_full_volume() {
        // Drive a whole fade from full volume with the fastest reload.
        let mut fade = Fade::Out {
            counter: 0,
            reload: 0,
        };
        let mut vol = FULL_VOLUME;
        let mut completed = false;
        for _ in 0..64 {
            let (f, v, done) = step_fade(fade, vol);
            fade = f;
            vol = v;
            if done {
                completed = true;
                break;
            }
        }
        assert!(completed, "fade never completed");
        assert_eq!(fade, Fade::None);
        assert_eq!(vol, FULL_VOLUME, "volume should reset to full after a fade");
    }

    #[test]
    fn render_samples_is_empty_before_any_play() {
        let mut audio = pcm_audio();
        assert!(audio.render_samples(4410).is_empty());
        // Silent (non-PCM) mode never creates an engine either.
        let mut silent = RunnerAudio {
            pcm_render: false,
            ..pcm_audio()
        };
        silent.play_music("theme");
        assert!(silent.render_samples(4410).is_empty());
        assert!(!silent.has_output());
    }

    #[test]
    fn pcm_play_renders_nonzero_samples_without_a_device() {
        let mut audio = pcm_audio();
        audio.play_music("theme");
        assert!(!audio.has_output(), "pcm mode must not open a device");
        assert!(
            audio.engine.is_some(),
            "pcm mode creates the engine on play"
        );

        // A few video frames so the sequencer triggers the first note.
        for _ in 0..5 {
            audio.update_frame();
        }
        let pcm = audio.render_samples(4410);
        assert_eq!(pcm.len(), 8820, "stereo frames: 2 * frames");
        assert!(
            pcm.iter().any(|s| *s != 0.0),
            "playing music must render non-silent samples"
        );
    }

    #[test]
    fn caller_buffer_matches_owned_stereo_and_zeroes_an_unpaired_sample() {
        let (mut a, mut b) = (pcm_audio(), pcm_audio());
        let mut buf = [f32::NAN; 1479];
        assert_eq!(a.render_samples_into(&mut buf), 0);
        assert!(buf.iter().all(|s| *s == 0.0));
        for audio in [&mut a, &mut b] {
            audio.play_music("theme");
            audio.update_frame();
        }
        for frames in [0, 738, 739, 3] {
            let n = 2 * frames;
            let expected = a.render_samples(frames);
            buf[n] = f32::NAN;
            assert_eq!(b.render_samples_into(&mut buf[..=n]), n);
            assert_eq!(expected, &buf[..n]);
            assert_eq!(buf[n], 0.0);
        }
    }

    #[test]
    fn pcm_play_music_dedups_like_native() {
        let mut audio = pcm_audio();
        audio.play_music("theme");
        audio.update_frame();
        {
            let e = audio.engine.as_ref().unwrap().lock().unwrap();
            assert_eq!(e.current_music.as_deref(), Some("theme"));
        }
        // Re-requesting the same track must not restart it…
        audio.play_music("theme");
        let e = audio.engine.as_ref().unwrap().lock().unwrap();
        assert_eq!(e.current_music.as_deref(), Some("theme"));
        assert_eq!(e.master_volume, FULL_VOLUME);
        assert_eq!(e.fade, Fade::None);
    }

    #[test]
    fn pcm_fade_out_completes_and_stops_music() {
        let mut audio = pcm_audio();
        audio.play_music("theme");
        for _ in 0..5 {
            audio.update_frame();
        }
        assert!(audio.render_samples(4410).iter().any(|s| *s != 0.0));

        audio.fade_out_music();
        // FADE_STEP_FRAMES * 7 volume steps plus slack to run the fade out.
        for _ in 0..200 {
            audio.update_frame();
        }
        let e = audio.engine.as_ref().unwrap().lock().unwrap();
        assert_eq!(e.fade, Fade::None, "fade state machine completed");
        assert!(e.current_music.is_none(), "music stopped after fade-out");
        assert_eq!(
            e.master_volume, FULL_VOLUME,
            "volume restored for next track"
        );
    }

    // ── Modern file audio (feature `modern-audio`) ───────────────────────

    /// A tiny 16-bit PCM mono WAV (the modern file-audio counterpart of
    /// `THEME_JSON`), so file-track tests never touch the real device.
    #[cfg(feature = "modern-audio")]
    fn test_wav_bytes() -> Vec<u8> {
        let rate = 8000u32;
        let seconds = 1u32;
        let samples = rate * seconds;
        let data_len = samples * 2;
        let mut wav = Vec::with_capacity(44 + data_len as usize);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data_len).to_le_bytes());
        wav.extend_from_slice(b"WAVE");
        wav.extend_from_slice(b"fmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&rate.to_le_bytes());
        wav.extend_from_slice(&(rate * 2).to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_len.to_le_bytes());
        for i in 0..samples {
            let v = (i as f32 * 2.0 * std::f32::consts::PI * 440.0 / rate as f32).sin();
            wav.extend_from_slice(&((v * 32000.0) as i16).to_le_bytes());
        }
        wav
    }

    /// A `RunnerAudio` loaded from an in-memory project containing one file
    /// track at `data/audio/music/town.wav` (PCM render, no device).
    #[cfg(feature = "modern-audio")]
    fn file_audio() -> RunnerAudio {
        use std::collections::HashMap;
        let mut map = HashMap::new();
        map.insert("data/audio/music/town.wav".to_string(), test_wav_bytes());
        let files = MemoryFiles::from(map);
        let mut audio = RunnerAudio::from_files(&files, "data", false);
        audio.set_pcm_render(true);
        audio
    }

    #[cfg(feature = "modern-audio")]
    #[test]
    fn file_tracks_load_with_path_ids() {
        let audio = file_audio();
        assert!(audio.has_track("music/town"), "extension-stripped path id");
        assert!(!audio.has_track("town"), "no bare filename ids");
    }

    #[cfg(feature = "modern-audio")]
    #[test]
    fn file_music_plays_and_renders_audio() {
        let mut audio = file_audio();
        audio.play_music("music/town");
        assert!(audio.engine.is_some(), "engine created on play");
        for _ in 0..3 {
            audio.update_frame();
        }
        let pcm = audio.render_samples(8000);
        assert_eq!(pcm.len(), 16_000, "stereo: 2 * frames");
        assert!(
            pcm.iter().any(|s| *s != 0.0),
            "file BGM must render non-silent samples"
        );
        // Still playing after one full second (loops).
        let e = audio.engine.as_ref().unwrap().lock().unwrap();
        assert_eq!(e.modern_music.as_deref(), Some("music/town"));
    }

    #[cfg(feature = "modern-audio")]
    #[test]
    fn file_music_dedups_and_stops() {
        let mut audio = file_audio();
        audio.play_music("music/town");
        audio.play_music("music/town"); // must not restart
        {
            let e = audio.engine.as_ref().unwrap().lock().unwrap();
            assert_eq!(e.modern_music.as_deref(), Some("music/town"));
            assert_eq!(e.modern.as_ref().unwrap().active_voices(), 1);
        } // drop the guard before mutating audio again

        audio.stop_music();
        let e = audio.engine.as_ref().unwrap().lock().unwrap();
        assert!(e.modern_music.is_none(), "file BGM slot freed");
    }

    #[cfg(feature = "modern-audio")]
    #[test]
    fn file_sfx_one_shot_finishes() {
        let mut audio = file_audio();
        audio.play_sound("music/town"); // reuse the wav as a one-shot sfx
        for _ in 0..5 {
            audio.update_frame();
        }
        let e = audio.engine.as_ref().unwrap().lock().unwrap();
        // SFX plays on its own bus; BGM slot stays empty.
        assert!(e.modern_music.is_none());
        assert_eq!(e.modern.as_ref().unwrap().active_voices(), 1);
    }

    #[cfg(feature = "modern-audio")]
    #[test]
    fn json_track_wins_over_file_track() {
        use std::collections::HashMap;
        let mut map = HashMap::new();
        map.insert(
            "data/audio/theme.json".to_string(),
            THEME_JSON.as_bytes().to_vec(),
        );
        map.insert("data/audio/theme.wav".to_string(), test_wav_bytes());
        let files = MemoryFiles::from(map);
        let mut audio = RunnerAudio::from_files(&files, "data", false);
        audio.set_pcm_render(true);
        // Same id "theme" in both libraries → JSON wins.
        audio.play_music("theme");
        let e = audio.engine.as_ref().unwrap().lock().unwrap();
        assert_eq!(
            e.current_music.as_deref(),
            Some("theme"),
            "JSON track played"
        );
        assert!(e.modern_music.is_none(), "file track not used");
    }

    #[test]
    fn nested_loops_json_loads_as_track_while_root_loops_json_stays_metadata() {
        use std::collections::HashMap;
        let mut map = HashMap::new();
        // Root `data/audio/loops.json` is loop-point metadata, NOT a TrackDef:
        map.insert(
            "data/audio/loops.json".to_string(),
            br#"{"music/overworld": 2.25}"#.to_vec(),
        );
        // Nested `data/audio/music/loops.json` IS a valid TrackDef JSON track!
        map.insert(
            "data/audio/music/loops.json".to_string(),
            THEME_JSON.as_bytes().to_vec(),
        );
        let files = MemoryFiles::from(map);
        let audio = RunnerAudio::from_files(&files, "data", false);
        assert!(
            audio.has_track("theme"),
            "nested data/audio/music/loops.json must load as a TrackDef track"
        );
        assert_eq!(audio.loop_points.get("music/overworld"), Some(&2.25));
    }

    #[cfg(feature = "modern-audio")]
    #[test]
    fn uppercase_audio_and_json_extensions_discover_identically_to_check() {
        use std::collections::HashMap;
        let mut map = HashMap::new();
        map.insert("data/audio/music/town.WAV".to_string(), test_wav_bytes());
        map.insert(
            "data/audio/music/town.WAV.META.JSON".to_string(),
            br#"{"loopStart": 1.5}"#.to_vec(),
        );
        map.insert(
            "data/audio/chip.JSON".to_string(),
            THEME_JSON.as_bytes().to_vec(),
        );
        let files = MemoryFiles::from(map);
        let audio = RunnerAudio::from_files(&files, "data", false);
        assert!(
            audio.has_track("music/town"),
            "uppercase .WAV track must load into RunnerAudio"
        );
        assert!(
            audio.has_track("theme"),
            "uppercase .JSON chiptune track must load into RunnerAudio"
        );
        assert_eq!(audio.loop_points.get("music/town"), Some(&1.5));
    }

    #[test]
    fn pop_bgm_state_restores_sustained_chiptune_notes_while_preserving_active_sfx() {
        let overworld: TrackDef = serde_json::from_str(
            r#"{
              "id": "overworld",
              "kind": "music",
              "tempo": 256,
              "channels": [
                {
                  "hw": "pulse1",
                  "commands": [
                    { "type": "note_type", "speed": 12, "param": 240 },
                    { "type": "octave", "value": 5 },
                    { "type": "note", "pitch": 7, "length": 10 },
                    { "type": "sound_ret" }
                  ]
                }
              ]
            }"#,
        )
        .unwrap();
        // Temporary battle track rests on pulse1 so APU ch1 is silenced while suspended.
        let battle_silent: TrackDef = serde_json::from_str(
            r#"{
              "id": "battle_silent",
              "kind": "music",
              "tempo": 256,
              "channels": [
                {
                  "hw": "pulse1",
                  "commands": [
                    { "type": "note_type", "speed": 12, "param": 240 },
                    { "type": "rest", "length": 10 },
                    { "type": "sound_ret" }
                  ]
                }
              ]
            }"#,
        )
        .unwrap();
        let sfx_pulse2: TrackDef = serde_json::from_str(
            r#"{
              "id": "sfx_pulse2",
              "kind": "sfx",
              "tempo": 256,
              "channels": [
                {
                  "hw": "pulse2",
                  "commands": [
                    { "type": "sfx_square_note", "length": 15, "volume_envelope": 240, "frequency": 1500 },
                    { "type": "sound_ret" }
                  ]
                }
              ]
            }"#,
        )
        .unwrap();
        let sfx_pulse1_short: TrackDef = serde_json::from_str(
            r#"{
              "id": "sfx_pulse1_short",
              "kind": "sfx",
              "tempo": 256,
              "channels": [
                {
                  "hw": "pulse1",
                  "commands": [
                    { "type": "sfx_square_note", "length": 1, "volume_envelope": 240, "frequency": 1024 },
                    { "type": "sound_ret" }
                  ]
                }
              ]
            }"#,
        )
        .unwrap();

        let mut library = AudioLibrary::new();
        library.insert(overworld);
        library.insert(battle_silent);
        library.insert(sfx_pulse2);
        library.insert(sfx_pulse1_short);
        let mut audio = RunnerAudio {
            library,
            #[cfg(feature = "modern-audio")]
            file_tracks: BTreeMap::new(),
            loop_points: HashMap::new(),
            bgm_volume: 1.0,
            sfx_volume: 1.0,
            requested_music: None,
            last_sfx: None,
            bgm_stack: Vec::new(),
            allow_device: false,
            pcm_render: true,
            engine: None,
            #[cfg(feature = "device-audio")]
            stream: None,
            init_failed: false,
            warned_ids: HashSet::new(),
        };

        // 1. Start sustained overworld note on pulse1 and verify audible PCM output.
        audio.play_music("overworld");
        audio.update_frame();
        let _ = audio.render_samples(256);
        audio.update_frame();
        let buf = audio.render_samples(256);
        let overworld_energy: f32 = buf.iter().map(|s| s.abs()).sum();
        assert!(
            overworld_energy > 1.0,
            "sustained overworld note must produce audible PCM samples (got {overworld_energy})"
        );

        // 2. Suspend overworld BGM and play `battle_silent` (which rests on pulse1, muting APU ch1).
        audio.push_bgm_state();
        audio.play_music("battle_silent");
        audio.update_frame();
        let buf = audio.render_samples(256);
        let silent_battle_energy: f32 = buf.iter().map(|s| s.abs()).sum();
        assert!(
            silent_battle_energy < 0.01,
            "resting battle track must silence pulse1 while overworld is suspended (got {silent_battle_energy})"
        );

        // 3. Trigger an active SFX on pulse2 right before popping BGM, mute SFX bus vs BGM bus
        //    separately to prove BOTH the resumed sustained pulse1 note AND the live pulse2 SFX survive!
        audio.play_sound("sfx_pulse2");
        audio.update_frame();
        audio.pop_bgm_state();

        // Mute SFX bus first to measure pure resumed BGM (`pulse1`) during a sustain frame (`ChannelOutput::None`):
        audio.set_sfx_volume(0.0);
        audio.set_bgm_volume(1.0);
        audio.update_frame();
        let buf = audio.render_samples(256);
        let resumed_bgm_energy: f32 = buf.iter().map(|s| s.abs()).sum();
        assert!(
            resumed_bgm_energy > 1.0,
            "resumed sustained chiptune note must immediately sound without waiting for next note trigger (got {resumed_bgm_energy})"
        );

        // Mute BGM bus and restore SFX bus to prove the live `pulse2` SFX was preserved across `pop_bgm_state`:
        audio.set_bgm_volume(0.0);
        audio.set_sfx_volume(1.0);
        let buf = audio.render_samples(256);
        let preserved_sfx_energy: f32 = buf.iter().map(|s| s.abs()).sum();
        assert!(
            preserved_sfx_energy > 1.0,
            "active chiptune SFX on pulse2 must remain audible across pop_bgm_state (got {preserved_sfx_energy})"
        );

        // 4. Sub-case: SFX temporarily covers `pulse1` at `push_bgm_state` and finishes before `pop_bgm_state`.
        audio.set_bgm_volume(1.0);
        audio.play_sound("sfx_pulse1_short");
        audio.update_frame();
        audio.push_bgm_state();
        audio.play_music("battle_silent");
        for _ in 0..4 {
            audio.update_frame();
        }
        audio.pop_bgm_state();
        audio.set_sfx_volume(0.0);
        audio.update_frame();
        let buf = audio.render_samples(256);
        let rebuilt_bgm_energy: f32 = buf.iter().map(|s| s.abs()).sum();
        assert!(
            rebuilt_bgm_energy > 1.0,
            "music channel covered by SFX at push_bgm_state must rebuild cleanly on pop_bgm_state (got {rebuilt_bgm_energy})"
        );
    }

    #[test]
    fn utf8_multibyte_audio_filenames_classify_and_load_without_panicking() {
        // `"music/森林.json"` is 17 UTF-8 bytes; `17 - ".meta.json".len() == 7`,
        // which falls inside the 3-byte codepoint `'森'` (`6..9`).
        // `"森林.json"` is 11 UTF-8 bytes; `11 - 10 == 1`, inside `'森'` (`0..3`).
        assert_eq!(
            classify_audio_asset_path("music/森林.json"),
            AudioAssetKind::ChiptuneJson
        );
        assert_eq!(
            classify_audio_asset_path("森林.json"),
            AudioAssetKind::ChiptuneJson
        );
        assert_eq!(
            classify_audio_asset_path("music/森林.OGG"),
            AudioAssetKind::ModernTrack {
                track_id: "music/森林".to_string(),
                ext: "ogg".to_string(),
            }
        );
        assert_eq!(
            classify_audio_asset_path("sfx/风.WAV"),
            AudioAssetKind::ModernTrack {
                track_id: "sfx/风".to_string(),
                ext: "wav".to_string(),
            }
        );
        assert_eq!(
            classify_audio_asset_path("music/森林.ogg.META.JSON"),
            AudioAssetKind::Reserved
        );
        assert_eq!(
            classify_audio_asset_path("music/.ogg"),
            AudioAssetKind::Other
        );
        assert_eq!(
            classify_audio_asset_path("music/.meta.json"),
            AudioAssetKind::Other
        );

        let mut track: TrackDef = serde_json::from_str(THEME_JSON).unwrap();
        track.id = "森林".to_string();
        let files = crate::vfs::MemoryFiles::new(
            [
                (
                    "data/audio/music/森林.json".to_string(),
                    serde_json::to_vec(&track).unwrap(),
                ),
                (
                    "data/audio/music/森林.ogg.META.JSON".to_string(),
                    br#"{"loopStart": 1.75}"#.to_vec(),
                ),
                (
                    "data/audio/曲.meta.json".to_string(),
                    br#"{"loop_start": 0.5}"#.to_vec(),
                ),
            ]
            .into(),
        );
        let audio = RunnerAudio::from_files(&files, "data", false);
        assert!(audio.library.get("森林").is_some());
        assert_eq!(audio.loop_points.get("music/森林"), Some(&1.75));
        assert_eq!(audio.loop_points.get("曲"), Some(&0.5));
    }
}
