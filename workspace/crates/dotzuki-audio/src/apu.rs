//! Game Boy Audio Processing Unit (APU) — master controller.
//!
//! Combines the 4 hardware channels, drives the frame sequencer, and
//! provides register-level read/write access (NR10-NR52 + wave RAM).

use crate::channel::{NoiseChannel, PulseChannel, WaveChannel};
use crate::CYCLES_PER_FRAME_SEQ_TICK;

// ── APU ──────────────────────────────────────────────────────────────────

/// Complete software APU playback state, including oscillator and frame-sequencer phase.
///
/// Capture this value with [`Apu::playback_state`], including when the APU is silent or
/// powered off. The value contains no register sink or device binding and cannot advance
/// playback. Sequencer state and device buffers remain with their respective owners.
///
/// With the `serde` feature, the value can round-trip through a snapshot without replacing
/// private counters with register defaults. Restoring this software state does not rewind
/// the phases of physical sound hardware connected through a register sink.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ApuPlaybackState {
    ch1: PulseChannel,
    ch2: PulseChannel,
    ch3: WaveChannel,
    ch4: NoiseChannel,
    nr50: u8,
    nr51: u8,
    power: bool,
    frame_seq_counter: u32,
    frame_seq_step: u8,
}

/// The Game Boy APU.
///
/// Tick this once per CPU cycle. The frame sequencer internally drives
/// length counters (256 Hz), volume envelopes (64 Hz), and frequency
/// sweep (128 Hz, channel 1 only).
#[derive(Debug, Clone)]
pub struct Apu {
    register_sink: Option<fn(u16, u8)>,
    // ── Channels ──
    /// Channel 1: Pulse with sweep.
    pub ch1: PulseChannel,
    /// Channel 2: Pulse (no sweep).
    pub ch2: PulseChannel,
    /// Channel 3: Wave.
    pub ch3: WaveChannel,
    /// Channel 4: Noise.
    pub ch4: NoiseChannel,

    // ── Master control ──
    /// NR50: Master volume. Bits 6-4 = left volume (0-7), bits 2-0 = right volume (0-7).
    /// Bit 7 = Vin left enable, bit 3 = Vin right enable (unused in pokered).
    pub nr50: u8,
    /// NR51: Sound panning. Each bit enables a channel on left (bits 7-4) or right (bits 3-0).
    pub nr51: u8,
    /// NR52: Sound on/off. Bit 7 = master enable. Bits 3-0 = channel status (read-only).
    pub power: bool,

    // ── Frame sequencer ──
    /// CPU cycle counter for frame sequencer ticks.
    frame_seq_counter: u32,
    /// Current frame sequencer step (0-7).
    frame_seq_step: u8,
}

impl Apu {
    pub fn new() -> Self {
        Self {
            register_sink: None,
            ch1: PulseChannel::new(true),  // Channel 1 has sweep
            ch2: PulseChannel::new(false), // Channel 2 does not
            ch3: WaveChannel::new(),
            ch4: NoiseChannel::new(),
            nr50: 0x77, // default: both L/R at max volume
            nr51: 0xFF, // default: all channels to both outputs
            power: false,
            frame_seq_counter: 0,
            frame_seq_step: 0,
        }
    }

    /// Forward accepted register writes to compatible physical sound hardware.
    /// The software APU remains available for deterministic tests and PCM output.
    pub fn set_register_sink(&mut self, sink: Option<fn(u16, u8)>) {
        self.register_sink = sink;
    }

    /// Capture all software playback fields without advancing time or writing registers.
    ///
    /// ```
    /// use dotzuki_audio::apu::Apu;
    ///
    /// let mut apu = Apu::new();
    /// apu.write_register(0xFF26, 0x80);
    /// apu.tick_n(12_345);
    /// let saved = apu.playback_state();
    /// apu.tick_n(777);
    /// apu.restore_playback_state(&saved);
    /// assert_eq!(apu.playback_state(), saved);
    /// ```
    pub fn playback_state(&self) -> ApuPlaybackState {
        ApuPlaybackState {
            ch1: self.ch1.clone(),
            ch2: self.ch2.clone(),
            ch3: self.ch3.clone(),
            ch4: self.ch4.clone(),
            nr50: self.nr50,
            nr51: self.nr51,
            power: self.power,
            frame_seq_counter: self.frame_seq_counter,
            frame_seq_step: self.frame_seq_step,
        }
    }

    /// Replace software playback fields while retaining this APU's register sink.
    ///
    /// This operation does not tick, trigger channels, write registers, or clamp counters
    /// to current periods. Use a state captured from a software APU; external sequencer
    /// state and physical sound hardware are not restored by this operation.
    pub fn restore_playback_state(&mut self, state: &ApuPlaybackState) {
        *self = Self {
            register_sink: self.register_sink,
            ch1: state.ch1.clone(),
            ch2: state.ch2.clone(),
            ch3: state.ch3.clone(),
            ch4: state.ch4.clone(),
            nr50: state.nr50,
            nr51: state.nr51,
            power: state.power,
            frame_seq_counter: state.frame_seq_counter,
            frame_seq_step: state.frame_seq_step,
        };
    }

    /// Restore software channel state (`ch1..ch4`) and corresponding `NR51`
    /// panning bits from `state` for every hardware channel (`0..4`) set in
    /// `channel_mask`, leaving unmasked channels (such as active SFX voices)
    /// and master volume (`NR50`) untouched.
    pub fn restore_channels_masked(&mut self, state: &ApuPlaybackState, channel_mask: u8) {
        if state.power && !self.power {
            self.power = true;
        }
        if channel_mask & 0x01 != 0 {
            self.ch1 = state.ch1.clone();
        }
        if channel_mask & 0x02 != 0 {
            self.ch2 = state.ch2.clone();
        }
        if channel_mask & 0x04 != 0 {
            self.ch3 = state.ch3.clone();
        }
        if channel_mask & 0x08 != 0 {
            self.ch4 = state.ch4.clone();
        }
        let mut pan_mask = 0u8;
        for hw in 0..4u8 {
            if (channel_mask >> hw) & 1 != 0 {
                pan_mask |= (1u8 << hw) | (1u8 << (hw + 4));
            }
        }
        self.nr51 = (self.nr51 & !pan_mask) | (state.nr51 & pan_mask);
    }

    /// Advance the APU by one CPU cycle.
    pub fn tick(&mut self) {
        if !self.power {
            return;
        }

        // Tick all channels
        self.ch1.tick();
        self.ch2.tick();
        self.ch3.tick();
        self.ch4.tick();

        // Frame sequencer
        self.frame_seq_counter += 1;
        if self.frame_seq_counter >= CYCLES_PER_FRAME_SEQ_TICK {
            self.frame_seq_counter = 0;
            self.clock_frame_sequencer();
        }
    }

    /// Advance the APU by `n` CPU cycles.
    pub fn tick_n(&mut self, n: u32) {
        for _ in 0..n {
            self.tick();
        }
    }

    /// Clock the frame sequencer (called at 512 Hz).
    fn clock_frame_sequencer(&mut self) {
        match self.frame_seq_step {
            0 => {
                // Length counter (256 Hz)
                self.tick_lengths();
            }
            1 => {
                // Nothing
            }
            2 => {
                // Length counter + Sweep (128 Hz)
                self.tick_lengths();
                self.ch1.tick_sweep();
            }
            3 => {
                // Nothing
            }
            4 => {
                // Length counter
                self.tick_lengths();
            }
            5 => {
                // Nothing
            }
            6 => {
                // Length counter + Sweep
                self.tick_lengths();
                self.ch1.tick_sweep();
            }
            7 => {
                // Volume envelope (64 Hz)
                self.tick_envelopes();
            }
            _ => unreachable!(),
        }
        self.frame_seq_step = (self.frame_seq_step + 1) & 7;
    }

    /// Tick all length counters.
    fn tick_lengths(&mut self) {
        self.ch1.tick_length();
        self.ch2.tick_length();
        self.ch3.tick_length();
        self.ch4.tick_length();
    }

    /// Tick all volume envelopes.
    fn tick_envelopes(&mut self) {
        self.ch1.tick_envelope();
        self.ch2.tick_envelope();
        self.ch4.tick_envelope();
        // ch3 (wave) does not have a volume envelope
    }

    /// Mix all channel outputs into a stereo sample pair (left, right).
    /// Each output is in range 0..=60 (4 channels × 15 max sample).
    /// Master volume (0-7) is applied.
    pub fn mix_sample(&self) -> (i16, i16) {
        if !self.power {
            return (0, 0);
        }

        let ch1_out = self.ch1.sample() as i16;
        let ch2_out = self.ch2.sample() as i16;
        let ch3_out = self.ch3.sample() as i16;
        let ch4_out = self.ch4.sample() as i16;

        let mut left: i16 = 0;
        let mut right: i16 = 0;

        // NR51 panning
        if self.nr51 & 0x10 != 0 {
            left += ch1_out;
        }
        if self.nr51 & 0x20 != 0 {
            left += ch2_out;
        }
        if self.nr51 & 0x40 != 0 {
            left += ch3_out;
        }
        if self.nr51 & 0x80 != 0 {
            left += ch4_out;
        }

        if self.nr51 & 0x01 != 0 {
            right += ch1_out;
        }
        if self.nr51 & 0x02 != 0 {
            right += ch2_out;
        }
        if self.nr51 & 0x04 != 0 {
            right += ch3_out;
        }
        if self.nr51 & 0x08 != 0 {
            right += ch4_out;
        }

        // Apply master volume (NR50)
        let left_vol = ((self.nr50 >> 4) & 0x07) as i16 + 1;
        let right_vol = (self.nr50 & 0x07) as i16 + 1;

        left *= left_vol;
        right *= right_vol;

        (left, right)
    }

    /// Mix channel outputs split into `((music_left, music_right), (sfx_left, sfx_right))`
    /// according to `sfx_mask` (bits `0..4` select whether `ch1..ch4` currently
    /// belong to an active SFX stream vs background music).
    ///
    /// When `music` and `sfx` gains are equal (`1.0`), `music + sfx` equals
    /// [`mix_sample`](Self::mix_sample) identically.
    pub fn mix_sample_split(&self, sfx_mask: u8) -> ((i16, i16), (i16, i16)) {
        if !self.power {
            return ((0, 0), (0, 0));
        }
        let samples = [
            self.ch1.sample() as i16,
            self.ch2.sample() as i16,
            self.ch3.sample() as i16,
            self.ch4.sample() as i16,
        ];
        let mut music_l: i16 = 0;
        let mut music_r: i16 = 0;
        let mut sfx_l: i16 = 0;
        let mut sfx_r: i16 = 0;
        for (i, &out) in samples.iter().enumerate() {
            let is_sfx = (sfx_mask >> i) & 1 != 0;
            if (self.nr51 >> (4 + i)) & 1 != 0 {
                if is_sfx {
                    sfx_l += out;
                } else {
                    music_l += out;
                }
            }
            if (self.nr51 >> i) & 1 != 0 {
                if is_sfx {
                    sfx_r += out;
                } else {
                    music_r += out;
                }
            }
        }
        let left_vol = ((self.nr50 >> 4) & 0x07) as i16 + 1;
        let right_vol = (self.nr50 & 0x07) as i16 + 1;
        (
            (music_l * left_vol, music_r * right_vol),
            (sfx_l * left_vol, sfx_r * right_vol),
        )
    }

    /// Write to an APU register (address $FF10-$FF3F).
    pub fn write_register(&mut self, addr: u16, val: u8) {
        // If power is off, only NR52 and wave RAM writes are allowed
        if !self.power {
            match addr {
                0xFF26 => { /* NR52 handled below */ }
                0xFF30..=0xFF3F => { /* wave RAM allowed */ }
                _ => return,
            }
        }

        if let Some(sink) = self.register_sink {
            sink(addr, val);
        }

        match addr {
            // ── Channel 1 (Pulse + Sweep) ──
            0xFF10 => {
                if let Some(ref mut sweep) = self.ch1.sweep {
                    sweep.write_nr10(val);
                }
            }
            0xFF11 => self.ch1.write_nrx1(val),
            0xFF12 => self.ch1.write_nrx2(val),
            0xFF13 => self.ch1.write_nrx3(val),
            0xFF14 => self.ch1.write_nrx4(val),

            // ── Channel 2 (Pulse) ──
            0xFF16 => self.ch2.write_nrx1(val),
            0xFF17 => self.ch2.write_nrx2(val),
            0xFF18 => self.ch2.write_nrx3(val),
            0xFF19 => self.ch2.write_nrx4(val),

            // ── Channel 3 (Wave) ──
            0xFF1A => self.ch3.write_nr30(val),
            0xFF1B => self.ch3.write_nr31(val),
            0xFF1C => self.ch3.write_nr32(val),
            0xFF1D => self.ch3.write_nr33(val),
            0xFF1E => self.ch3.write_nr34(val),

            // ── Channel 4 (Noise) ──
            0xFF20 => self.ch4.write_nr41(val),
            0xFF21 => self.ch4.write_nr42(val),
            0xFF22 => self.ch4.write_nr43(val),
            0xFF23 => self.ch4.write_nr44(val),

            // ── Master control ──
            0xFF24 => self.nr50 = val,
            0xFF25 => self.nr51 = val,
            0xFF26 => {
                let new_power = val & 0x80 != 0;
                if !new_power && self.power {
                    self.power_off();
                } else if new_power && !self.power {
                    self.power_on();
                }
            }

            // ── Wave RAM ──
            0xFF30..=0xFF3F => {
                let idx = (addr - 0xFF30) as usize;
                self.ch3.wave_ram[idx] = val;
            }

            _ => {} // unmapped
        }
    }

    /// Read from an APU register (address $FF10-$FF3F).
    pub fn read_register(&self, addr: u16) -> u8 {
        match addr {
            // ── Channel 1 ──
            0xFF10 => {
                if let Some(ref sweep) = self.ch1.sweep {
                    sweep.read_nr10() | 0x80 // bit 7 unused, reads 1
                } else {
                    0xFF
                }
            }
            0xFF11 => (self.ch1.duty as u8) << 6 | 0x3F, // only duty bits readable
            0xFF12 => self.ch1.envelope.read_nrx2(),
            0xFF13 => 0xFF, // write-only
            0xFF14 => {
                if self.ch1.length.enabled {
                    0xBF | 0x40
                } else {
                    0xBF
                }
            }

            // ── Channel 2 ──
            0xFF15 => 0xFF, // NR20 unused
            0xFF16 => (self.ch2.duty as u8) << 6 | 0x3F,
            0xFF17 => self.ch2.envelope.read_nrx2(),
            0xFF18 => 0xFF,
            0xFF19 => {
                if self.ch2.length.enabled {
                    0xBF | 0x40
                } else {
                    0xBF
                }
            }

            // ── Channel 3 ──
            0xFF1A => {
                if self.ch3.dac_enabled {
                    0x7F | 0x80
                } else {
                    0x7F
                }
            }
            0xFF1B => 0xFF, // write-only
            0xFF1C => (self.ch3.volume_code << 5) | 0x9F,
            0xFF1D => 0xFF,
            0xFF1E => {
                if self.ch3.length.enabled {
                    0xBF | 0x40
                } else {
                    0xBF
                }
            }

            // ── Channel 4 ──
            0xFF1F => 0xFF, // NR40 unused
            0xFF20 => 0xFF, // write-only
            0xFF21 => self.ch4.envelope.read_nrx2(),
            0xFF22 => {
                (self.ch4.clock_shift << 4)
                    | if self.ch4.width_mode { 0x08 } else { 0x00 }
                    | self.ch4.divisor_code
            }
            0xFF23 => {
                if self.ch4.length.enabled {
                    0xBF | 0x40
                } else {
                    0xBF
                }
            }

            // ── Master control ──
            0xFF24 => self.nr50,
            0xFF25 => self.nr51,
            0xFF26 => {
                let mut val = 0x70; // bits 6-4 always read 1
                if self.power {
                    val |= 0x80;
                }
                if self.ch1.enabled {
                    val |= 0x01;
                }
                if self.ch2.enabled {
                    val |= 0x02;
                }
                if self.ch3.enabled {
                    val |= 0x04;
                }
                if self.ch4.enabled {
                    val |= 0x08;
                }
                val
            }

            // ── Wave RAM ──
            0xFF30..=0xFF3F => {
                let idx = (addr - 0xFF30) as usize;
                self.ch3.wave_ram[idx]
            }

            _ => 0xFF,
        }
    }

    /// Power off: clear all registers, disable all channels.
    fn power_off(&mut self) {
        self.ch1 = PulseChannel::new(true);
        self.ch2 = PulseChannel::new(false);
        // Wave RAM is NOT cleared on power off
        let wave_ram_backup = self.ch3.wave_ram;
        self.ch3 = WaveChannel::new();
        self.ch3.wave_ram = wave_ram_backup;
        self.ch4 = NoiseChannel::new();
        self.nr50 = 0;
        self.nr51 = 0;
        self.power = false;
        self.frame_seq_counter = 0;
        self.frame_seq_step = 0;
    }

    /// Power on: just set the flag, channels stay cleared.
    fn power_on(&mut self) {
        self.power = true;
        self.frame_seq_counter = 0;
        self.frame_seq_step = 0;
    }
}

impl Default for Apu {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
#[path = "apu_playback_state_tests.rs"]
mod playback_state_tests;

#[cfg(test)]
mod register_sink_tests {
    use super::*;
    use std::sync::Mutex;
    static WRITES: Mutex<Vec<(u16, u8)>> = Mutex::new(Vec::new());
    fn record(address: u16, value: u8) {
        WRITES.lock().unwrap().push((address, value));
    }

    #[test]
    fn forwards_power_wave_and_channel_writes_but_respects_power_off() {
        let mut apu = Apu::new();
        apu.set_register_sink(Some(record));
        apu.write_register(0xFF12, 0xF0);
        assert!(WRITES.lock().unwrap().is_empty());
        for (address, value) in [
            (0xFF30, 0xAB),
            (0xFF26, 0x80),
            (0xFF12, 0xF0),
            (0xFF14, 0x87),
            (0xFF24, 0x53),
            (0xFF25, 0x11),
            (0xFF26, 0),
        ] {
            apu.write_register(address, value);
        }
        assert_eq!(
            *WRITES.lock().unwrap(),
            vec![
                (0xFF30, 0xAB),
                (0xFF26, 0x80),
                (0xFF12, 0xF0),
                (0xFF14, 0x87),
                (0xFF24, 0x53),
                (0xFF25, 0x11),
                (0xFF26, 0)
            ]
        );
        assert!(!apu.power);
        apu.set_register_sink(None);
        apu.write_register(0xFF26, 0x80);
        assert_eq!(WRITES.lock().unwrap().len(), 7);
    }
}
