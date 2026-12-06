//! Standard MIDI File (`.mid`) → dotzuki GB-APU `TrackDef` JSON converter.
//!
//! Parses SMF Type 0 and Type 1 files with zero external dependencies, maps up
//! to 4 melodic/percussion channels onto `pulse1`, `pulse2`, `wave`, and
//! `noise`, and emits a ready-to-play `data/audio/` JSON track.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};

/// CLI arguments for `dotzuki import-midi`.
pub struct MidiImportArgs {
    pub input: PathBuf,
    pub out: Option<PathBuf>,
    pub id: Option<String>,
    pub name: Option<String>,
}

#[derive(Debug, Clone)]
struct MidiNote {
    start_tick: u64,
    end_tick: u64,
    key: u8,
    channel: u8,
}

pub fn run(args: &MidiImportArgs) -> Result<PathBuf> {
    let bytes = fs::read(&args.input)
        .with_context(|| format!("failed to read MIDI file {}", args.input.display()))?;
    let stem = args
        .input
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("track");
    let id = args.id.as_deref().unwrap_or(stem);
    let name = args.name.as_deref().unwrap_or(stem);
    let track_json = convert_midi_to_track_json(&bytes, id, name)?;
    let out = args
        .out
        .clone()
        .unwrap_or_else(|| args.input.with_extension("json"));
    if let Some(parent) = out.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    fs::write(&out, serde_json::to_string_pretty(&track_json)?)
        .with_context(|| format!("failed to write {}", out.display()))?;
    println!("Converted {} → {}", args.input.display(), out.display());
    Ok(out)
}

/// Parse a Standard MIDI File byte slice and convert it to a `TrackDef` JSON value.
pub fn convert_midi_to_track_json(bytes: &[u8], id: &str, name: &str) -> Result<Value> {
    if bytes.len() < 14 || &bytes[0..4] != b"MThd" {
        bail!("not a valid Standard MIDI file (missing MThd header)");
    }
    let header_len = u32::from_be_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]) as usize;
    if header_len < 6 || 8 + header_len > bytes.len() {
        bail!("truncated MIDI header");
    }
    let track_count = u16::from_be_bytes([bytes[10], bytes[11]]) as usize;
    let division = u16::from_be_bytes([bytes[12], bytes[13]]);
    let ticks_per_quarter = if division & 0x8000 == 0 {
        u64::from(division.max(1))
    } else {
        480
    };

    let mut pos = 8 + header_len;
    let mut notes: Vec<MidiNote> = Vec::new();
    let mut tempo_us_per_quarter: u32 = 500_000; // 120 BPM default

    for _ in 0..track_count {
        if pos + 8 > bytes.len() || &bytes[pos..pos + 4] != b"MTrk" {
            break;
        }
        let len = u32::from_be_bytes([
            bytes[pos + 4],
            bytes[pos + 5],
            bytes[pos + 6],
            bytes[pos + 7],
        ]) as usize;
        pos += 8;
        let end = (pos + len).min(bytes.len());
        parse_track(&bytes[pos..end], &mut notes, &mut tempo_us_per_quarter);
        pos = end;
    }

    // Group notes by MIDI channel (preserving monophonic top-note per channel).
    let mut by_channel: BTreeMap<u8, Vec<MidiNote>> = BTreeMap::new();
    for note in notes {
        by_channel.entry(note.channel).or_default().push(note);
    }

    // Assign MIDI channel 9 (percussion) to `noise`, and up to 3 melodic
    // channels to `pulse1`, `pulse2`, `wave`.
    let mut hw_channels: Vec<Value> = Vec::new();
    let melodic_hw = ["pulse1", "pulse2", "wave"];
    let mut melodic_idx = 0usize;
    let step_ticks = (ticks_per_quarter / 4).max(1); // 16th-note grid

    for (ch, mut ch_notes) in by_channel {
        let hw = if ch == 9 {
            "noise"
        } else if melodic_idx < melodic_hw.len() {
            let h = melodic_hw[melodic_idx];
            melodic_idx += 1;
            h
        } else {
            continue;
        };
        ch_notes.sort_by_key(|n| (n.start_tick, std::cmp::Reverse(n.key)));
        let commands = encode_channel_commands(&ch_notes, step_ticks, hw == "noise");
        if !commands.is_empty() {
            hw_channels.push(json!({
                "hw": hw,
                "commands": commands,
            }));
        }
    }

    // Map MIDI BPM onto dotzuki 8.8 tempo (120 BPM ≈ 256).
    let bpm = 60_000_000.0 / f64::from(tempo_us_per_quarter.max(1));
    let tempo = ((bpm / 120.0) * 256.0).round().clamp(64.0, 1024.0) as u32;

    Ok(json!({
        "id": id,
        "kind": "music",
        "name": name,
        "tempo": tempo,
        "channels": hw_channels,
    }))
}

fn read_vlq(data: &[u8], pos: &mut usize) -> u64 {
    let mut val = 0u64;
    for _ in 0..4 {
        if *pos >= data.len() {
            break;
        }
        let b = data[*pos];
        *pos += 1;
        val = (val << 7) | u64::from(b & 0x7F);
        if b & 0x80 == 0 {
            break;
        }
    }
    val
}

fn parse_track(data: &[u8], notes: &mut Vec<MidiNote>, tempo_us: &mut u32) {
    let mut pos = 0usize;
    let mut tick = 0u64;
    let mut running_status = 0u8;
    let mut active: BTreeMap<(u8, u8), u64> = BTreeMap::new();

    while pos < data.len() {
        tick += read_vlq(data, &mut pos);
        if pos >= data.len() {
            break;
        }
        let byte = data[pos];
        let status = if byte & 0x80 != 0 {
            pos += 1;
            if byte < 0xF0 {
                running_status = byte;
            }
            byte
        } else {
            running_status
        };

        if status == 0xFF {
            if pos >= data.len() {
                break;
            }
            let meta_type = data[pos];
            pos += 1;
            let len = read_vlq(data, &mut pos) as usize;
            if meta_type == 0x51 && len == 3 && pos + 3 <= data.len() {
                *tempo_us = (u32::from(data[pos]) << 16)
                    | (u32::from(data[pos + 1]) << 8)
                    | u32::from(data[pos + 2]);
            }
            pos = (pos + len).min(data.len());
            if meta_type == 0x2F {
                break;
            }
        } else if status == 0xF0 || status == 0xF7 {
            let len = read_vlq(data, &mut pos) as usize;
            pos = (pos + len).min(data.len());
        } else {
            let kind = status & 0xF0;
            let ch = status & 0x0F;
            match kind {
                0x80 | 0x90 => {
                    if pos + 2 > data.len() {
                        break;
                    }
                    let key = data[pos];
                    let vel = data[pos + 1];
                    pos += 2;
                    let is_on = kind == 0x90 && vel > 0;
                    if is_on {
                        active.insert((ch, key), tick);
                    } else if let Some(start_tick) = active.remove(&(ch, key)) {
                        if tick > start_tick {
                            notes.push(MidiNote {
                                start_tick,
                                end_tick: tick,
                                key,
                                channel: ch,
                            });
                        }
                    }
                }
                0xA0 | 0xB0 | 0xE0 => pos = (pos + 2).min(data.len()),
                0xC0 | 0xD0 => pos = (pos + 1).min(data.len()),
                _ => break,
            }
        }
    }
}

fn encode_channel_commands(notes: &[MidiNote], step_ticks: u64, is_noise: bool) -> Vec<Value> {
    let mut cmds: Vec<Value> = Vec::new();
    let mut cursor_tick = 0u64;
    let mut current_octave: Option<u8> = None;

    for note in notes {
        if note.start_tick < cursor_tick {
            continue; // monophonic channel: skip overlapping chord tones
        }
        if note.start_tick > cursor_tick {
            let gap = ((note.start_tick - cursor_tick) / step_ticks)
                .max(1)
                .min(16) as u8;
            cmds.push(json!({ "type": "rest", "length": gap }));
        }
        let dur = ((note.end_tick.saturating_sub(note.start_tick)) / step_ticks)
            .max(1)
            .min(16) as u8;
        if is_noise {
            cmds.push(json!({ "type": "note", "pitch": (note.key % 12), "length": dur }));
        } else {
            let octave = (note.key / 12).saturating_sub(1).clamp(1, 8);
            let pitch = note.key % 12;
            if current_octave != Some(octave) {
                cmds.push(json!({ "type": "octave", "value": octave }));
                current_octave = Some(octave);
            }
            cmds.push(json!({ "type": "note", "pitch": pitch, "length": dur }));
        }
        cursor_tick = note.end_tick;
    }
    cmds
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_simple_smf_type0_midi_to_track_json() {
        // Minimal SMF Type 0: 1 track, 96 PPQ, C4 quarter note + E4 quarter note.
        let mut smf: Vec<u8> = Vec::new();
        smf.extend_from_slice(b"MThd");
        smf.extend_from_slice(&6u32.to_be_bytes());
        smf.extend_from_slice(&0u16.to_be_bytes()); // format 0
        smf.extend_from_slice(&1u16.to_be_bytes()); // 1 track
        smf.extend_from_slice(&96u16.to_be_bytes()); // 96 ticks/quarter

        let track: Vec<u8> = vec![
            0x00, 0x90, 60, 100, // tick 0: C4 on
            0x60, 0x80, 60, 0, // tick 96: C4 off
            0x00, 0x90, 64, 100, // tick 96: E4 on
            0x60, 0x80, 64, 0, // tick 192: E4 off
            0x00, 0xFF, 0x2F, 0x00, // end of track
        ];
        smf.extend_from_slice(b"MTrk");
        smf.extend_from_slice(&(track.len() as u32).to_be_bytes());
        smf.extend_from_slice(&track);

        let val = convert_midi_to_track_json(&smf, "town", "Town Theme").unwrap();
        assert_eq!(val["id"], "town");
        assert_eq!(val["kind"], "music");
        assert_eq!(val["tempo"], 256);
        let ch = &val["channels"][0];
        assert_eq!(ch["hw"], "pulse1");
        let cmds = ch["commands"].as_array().unwrap();
        assert!(cmds.len() >= 3, "octave + 2 notes: {cmds:?}");
        assert_eq!(cmds[0]["type"], "octave");
        assert_eq!(cmds[0]["value"], 4);
        assert_eq!(cmds[1]["type"], "note");
        assert_eq!(cmds[1]["pitch"], 0); // C
        assert_eq!(cmds[2]["pitch"], 4); // E
    }
}
