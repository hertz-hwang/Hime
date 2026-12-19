//! Pure-Rust audio DSP utilities for voice input:
//! - Linear/cubic resampling to 16 kHz mono f32
//! - DC-centered RMS/peak loudness metering (dBFS)
//! - Two-stage silence gate (absolute + adaptive relative noise floor)
//! - Adaptive release-tail frame energy tracker (200 ms -> 600 ms)
//! - 16-bit PCM WAV encoder/decoder for retained recordings
//! - Procedural synthesizer for all 8 feedback sound themes x 5 cues

use std::f32::consts::TAU;
use std::io;

use crate::settings::SoundTheme;

pub const TARGET_SAMPLE_RATE: u32 = 16_000;
/// 30 ms analysis window at 16 kHz.
const SILENCE_WINDOW_SAMPLES: usize = 480;
/// Absolute loudness ceiling above which a clip always passes to VAD/ASR.
const SILENCE_THRESHOLD_DBFS: f32 = -50.0;
/// Margin above the clip's own estimated noise floor for quiet microphones.
const SILENCE_RELATIVE_MARGIN_DB: f32 = 12.0;
/// Floor below which even a quiet room does not count as speech.
const SILENCE_RELATIVE_FLOOR_DBFS: f32 = -66.0;
/// Minimum contiguous active windows (6 x 30 ms = 180 ms) for quiet speech.
const SILENCE_SUSTAINED_WINDOWS: usize = 6;
/// Digital silence floor in dBFS.
pub const SILENCE_FLOOR_DBFS: f32 = -120.0;

/// Loudness measurements for one audio chunk.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AudioMeter {
    pub rms: f32,
    pub peak: f32,
    pub dbfs: f32,
}

/// Compute DC-centered RMS, peak, and dBFS for a slice of mono f32 samples.
pub fn measure_meter(samples: &[f32]) -> AudioMeter {
    if samples.is_empty() {
        return AudioMeter {
            rms: 0.0,
            peak: 0.0,
            dbfs: SILENCE_FLOOR_DBFS,
        };
    }
    let count = samples.len() as f32;
    let mean = samples.iter().copied().sum::<f32>() / count;
    let mut sum_sq = 0.0_f32;
    let mut peak = 0.0_f32;
    for &s in samples {
        if !s.is_finite() {
            continue;
        }
        let centered = s - mean;
        sum_sq += centered * centered;
        peak = peak.max(centered.abs());
    }
    let rms = (sum_sq / count).sqrt();
    let dbfs = if rms <= 1e-6 {
        SILENCE_FLOOR_DBFS
    } else {
        (20.0 * rms.log10()).max(SILENCE_FLOOR_DBFS)
    };
    AudioMeter { rms, peak, dbfs }
}

/// Resample mono f32 PCM from `src_rate` to `dst_rate` using cubic Hermite interpolation
/// (with lightweight box pre-filtering when downsampling by >= 2x to suppress aliasing).
pub fn resample_mono(input: &[f32], src_rate: u32, dst_rate: u32) -> Vec<f32> {
    if input.is_empty() || src_rate == 0 || dst_rate == 0 {
        return Vec::new();
    }
    if src_rate == dst_rate {
        return input
            .iter()
            .map(|&s| if s.is_finite() { s.clamp(-1.0, 1.0) } else { 0.0 })
            .collect();
    }

    let ratio = src_rate as f64 / dst_rate as f64;
    let out_len = ((input.len() as f64) / ratio).round().max(1.0) as usize;
    let mut out = Vec::with_capacity(out_len);

    // Anti-alias low-pass average when downsampling significantly (e.g. 48 kHz -> 16 kHz).
    let half_taps = if ratio >= 1.8 {
        (ratio * 0.5).floor() as isize
    } else {
        0
    };

    let sample_at = |idx: isize| -> f32 {
        let clamped = idx.clamp(0, input.len() as isize - 1) as usize;
        let v = input[clamped];
        if v.is_finite() { v } else { 0.0 }
    };

    for i in 0..out_len {
        let pos = i as f64 * ratio;
        if half_taps > 0 {
            let center = pos.round() as isize;
            let mut acc = 0.0_f32;
            let mut wsum = 0.0_f32;
            for k in -half_taps..=half_taps {
                let x = (center + k) as f64 - pos;
                let w = (1.0 - (x.abs() / (half_taps as f64 + 1.0))).max(0.0) as f32;
                acc += sample_at(center + k) * w;
                wsum += w;
            }
            let v = if wsum > 0.0 { acc / wsum } else { 0.0 };
            out.push(v.clamp(-1.0, 1.0));
        } else {
            let idx = pos.floor() as isize;
            let t = (pos - idx as f64) as f32;
            let y0 = sample_at(idx - 1);
            let y1 = sample_at(idx);
            let y2 = sample_at(idx + 1);
            let y3 = sample_at(idx + 2);
            let c0 = y1;
            let c1 = 0.5 * (y2 - y0);
            let c2 = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
            let c3 = 0.5 * (y3 - y0) + 1.5 * (y1 - y2);
            let val = ((c3 * t + c2) * t + c1) * t + c0;
            out.push(val.clamp(-1.0, 1.0));
        }
    }
    out
}

/// Evaluate whether a 16 kHz mono clip has enough acoustic energy to be worth
/// sending to VAD/ASR, rejecting digital silence and stationary room noise.
pub fn has_acoustic_activity(samples_16k: &[f32]) -> bool {
    if samples_16k.len() < SILENCE_WINDOW_SAMPLES {
        return measure_meter(samples_16k).dbfs >= SILENCE_THRESHOLD_DBFS;
    }
    let mut window_db = Vec::with_capacity(samples_16k.len() / SILENCE_WINDOW_SAMPLES);
    for chunk in samples_16k.chunks_exact(SILENCE_WINDOW_SAMPLES) {
        let db = measure_meter(chunk).dbfs;
        if db >= SILENCE_THRESHOLD_DBFS {
            return true;
        }
        window_db.push(db);
    }
    if window_db.len() < SILENCE_SUSTAINED_WINDOWS {
        return false;
    }
    let mut sorted = window_db.clone();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let floor = sorted[sorted.len() / 5]; // 20th percentile noise floor
    let threshold = (floor + SILENCE_RELATIVE_MARGIN_DB).max(SILENCE_RELATIVE_FLOOR_DBFS);

    let mut run = 0usize;
    for db in window_db {
        if db >= threshold {
            run += 1;
            if run >= SILENCE_SUSTAINED_WINDOWS {
                return true;
            }
        } else {
            run = 0;
        }
    }
    false
}

/// Encode 16 kHz (or arbitrary sample rate) mono f32 PCM into a standard 16-bit WAV byte buffer.
pub fn encode_wav_i16(samples: &[f32], sample_rate: u32) -> Vec<u8> {
    let data_bytes = (samples.len() * 2) as u32;
    let riff_size = 36u32.saturating_add(data_bytes);
    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_size.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes()); // PCM chunk size
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM format
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&(sample_rate * 2).to_le_bytes()); // byte rate
    out.extend_from_slice(&2u16.to_le_bytes()); // block align
    out.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    for &s in samples {
        let clamped = if s.is_finite() { s.clamp(-1.0, 1.0) } else { 0.0 };
        let i = (clamped * 32_767.0).round() as i16;
        out.extend_from_slice(&i.to_le_bytes());
    }
    out
}

/// Decode a mono 16-bit PCM WAV buffer into `(samples_f32, sample_rate)`.
pub fn decode_wav_i16(bytes: &[u8]) -> io::Result<(Vec<f32>, u32)> {
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "not a valid RIFF/WAVE file",
        ));
    }
    let mut pos = 12usize;
    let mut sample_rate = TARGET_SAMPLE_RATE;
    let mut channels = 1u16;
    let mut bits_per_sample = 16u16;
    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let size = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().unwrap()) as usize;
        let body_start = pos + 8;
        let body_end = body_start.saturating_add(size).min(bytes.len());
        if id == b"fmt " && body_end - body_start >= 16 {
            channels = u16::from_le_bytes(bytes[body_start + 2..body_start + 4].try_into().unwrap());
            sample_rate =
                u32::from_le_bytes(bytes[body_start + 4..body_start + 8].try_into().unwrap());
            bits_per_sample =
                u16::from_le_bytes(bytes[body_start + 14..body_start + 16].try_into().unwrap());
        } else if id == b"data" {
            if bits_per_sample != 16 || channels == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "only 16-bit PCM WAV is supported",
                ));
            }
            let frame_bytes = 2 * usize::from(channels);
            let frames = (body_end - body_start) / frame_bytes;
            let mut out = Vec::with_capacity(frames);
            for frame in 0..frames {
                let mut sum = 0.0_f32;
                for ch in 0..usize::from(channels) {
                    let off = body_start + frame * frame_bytes + ch * 2;
                    let sample = i16::from_le_bytes([bytes[off], bytes[off + 1]]);
                    sum += f32::from(sample) / 32_768.0;
                }
                out.push((sum / f32::from(channels)).clamp(-1.0, 1.0));
            }
            return Ok((out, sample_rate));
        }
        pos = body_end + (size & 1);
    }
    Err(io::Error::new(
        io::ErrorKind::InvalidData,
        "WAV missing data chunk",
    ))
}

/// Which feedback cue to synthesize.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SoundCue {
    Start,
    Stop,
    Cancel,
    Done,
    Error,
}

impl SoundCue {
    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "start" => Some(Self::Start),
            "stop" => Some(Self::Stop),
            "cancel" => Some(Self::Cancel),
            "done" => Some(Self::Done),
            "error" => Some(Self::Error),
            _ => None,
        }
    }
}

/// Procedurally synthesize a crisp, studio-grade 44.1 kHz WAV cue for any of
/// the 8 built-in sound themes without bundling external audio files.
pub fn synthesize_cue_wav(theme: SoundTheme, cue: SoundCue) -> Vec<u8> {
    const SR: u32 = 44_100;
    let samples = match (theme, cue) {
        (SoundTheme::Signature, SoundCue::Start) => synth_two_tone(SR, 520.0, 780.0, 0.055, 0.065, 0.28, Wave::Sine),
        (SoundTheme::Signature, SoundCue::Stop) => synth_two_tone(SR, 680.0, 460.0, 0.050, 0.065, 0.25, Wave::Sine),
        (SoundTheme::Signature, SoundCue::Cancel) => synth_two_tone(SR, 390.0, 260.0, 0.045, 0.075, 0.25, Wave::Triangle),
        (SoundTheme::Signature, SoundCue::Done) => synth_two_tone(SR, 660.0, 990.0, 0.040, 0.080, 0.22, Wave::Sine),
        (SoundTheme::Signature, SoundCue::Error) => synth_two_tone(SR, 240.0, 185.0, 0.075, 0.095, 0.30, Wave::Triangle),

        (SoundTheme::Classic, SoundCue::Start) => synth_chirp(SR, 440.0, 620.0, 0.075, 0.28, Wave::Sine),
        (SoundTheme::Classic, SoundCue::Stop) => synth_chirp(SR, 580.0, 410.0, 0.075, 0.25, Wave::Sine),
        (SoundTheme::Classic, SoundCue::Cancel) => synth_chirp(SR, 330.0, 220.0, 0.090, 0.25, Wave::Triangle),
        (SoundTheme::Classic, SoundCue::Done) => synth_chirp(SR, 740.0, 880.0, 0.060, 0.20, Wave::Sine),
        (SoundTheme::Classic, SoundCue::Error) => synth_two_tone(SR, 210.0, 165.0, 0.080, 0.100, 0.30, Wave::Triangle),

        (SoundTheme::Click, SoundCue::Start) => synth_click(SR, 1_900.0, 0.022, 0.35),
        (SoundTheme::Click, SoundCue::Stop) => synth_click(SR, 1_350.0, 0.024, 0.32),
        (SoundTheme::Click, SoundCue::Cancel) => synth_two_tone(SR, 900.0, 520.0, 0.018, 0.026, 0.28, Wave::Triangle),
        (SoundTheme::Click, SoundCue::Done) => synth_click(SR, 2_400.0, 0.020, 0.26),
        (SoundTheme::Click, SoundCue::Error) => synth_two_tone(SR, 320.0, 220.0, 0.045, 0.065, 0.30, Wave::Triangle),

        (SoundTheme::Soft, SoundCue::Start) => synth_chirp(SR, 392.0, 523.25, 0.105, 0.22, Wave::Sine),
        (SoundTheme::Soft, SoundCue::Stop) => synth_chirp(SR, 493.88, 349.23, 0.105, 0.20, Wave::Sine),
        (SoundTheme::Soft, SoundCue::Cancel) => synth_chirp(SR, 311.13, 233.08, 0.110, 0.20, Wave::Sine),
        (SoundTheme::Soft, SoundCue::Done) => synth_chirp(SR, 523.25, 659.25, 0.090, 0.18, Wave::Sine),
        (SoundTheme::Soft, SoundCue::Error) => synth_chirp(SR, 246.94, 185.0, 0.120, 0.24, Wave::Sine),

        (SoundTheme::Wood, SoundCue::Start) => synth_woodblock(SR, 820.0, 0.055, 0.38),
        (SoundTheme::Wood, SoundCue::Stop) => synth_woodblock(SR, 610.0, 0.058, 0.34),
        (SoundTheme::Wood, SoundCue::Cancel) => synth_woodblock(SR, 410.0, 0.070, 0.34),
        (SoundTheme::Wood, SoundCue::Done) => synth_woodblock(SR, 1_040.0, 0.050, 0.30),
        (SoundTheme::Wood, SoundCue::Error) => synth_woodblock(SR, 290.0, 0.095, 0.36),

        (SoundTheme::Analog, SoundCue::Start) => synth_two_tone(SR, 440.0, 659.25, 0.055, 0.075, 0.26, Wave::Triangle),
        (SoundTheme::Analog, SoundCue::Stop) => synth_two_tone(SR, 587.33, 392.0, 0.055, 0.075, 0.24, Wave::Triangle),
        (SoundTheme::Analog, SoundCue::Cancel) => synth_two_tone(SR, 329.63, 220.0, 0.055, 0.085, 0.24, Wave::Triangle),
        (SoundTheme::Analog, SoundCue::Done) => synth_two_tone(SR, 659.25, 880.0, 0.045, 0.075, 0.22, Wave::Triangle),
        (SoundTheme::Analog, SoundCue::Error) => synth_two_tone(SR, 220.0, 155.56, 0.070, 0.095, 0.28, Wave::Triangle),

        (SoundTheme::Thock, SoundCue::Start) => synth_woodblock(SR, 460.0, 0.045, 0.42),
        (SoundTheme::Thock, SoundCue::Stop) => synth_woodblock(SR, 340.0, 0.048, 0.38),
        (SoundTheme::Thock, SoundCue::Cancel) => synth_woodblock(SR, 240.0, 0.060, 0.38),
        (SoundTheme::Thock, SoundCue::Done) => synth_woodblock(SR, 580.0, 0.042, 0.32),
        (SoundTheme::Thock, SoundCue::Error) => synth_two_tone(SR, 195.0, 150.0, 0.060, 0.085, 0.36, Wave::Triangle),

        (SoundTheme::RiseAndFall, SoundCue::Start) => synth_chirp(SR, 370.0, 587.33, 0.095, 0.24, Wave::Sine),
        (SoundTheme::RiseAndFall, SoundCue::Stop) => synth_chirp(SR, 523.25, 311.13, 0.110, 0.23, Wave::Sine),
        (SoundTheme::RiseAndFall, SoundCue::Cancel) => synth_chirp(SR, 330.0, 210.0, 0.100, 0.23, Wave::Triangle),
        (SoundTheme::RiseAndFall, SoundCue::Done) => synth_chirp(SR, 587.33, 783.99, 0.080, 0.20, Wave::Sine),
        (SoundTheme::RiseAndFall, SoundCue::Error) => synth_chirp(SR, 250.0, 170.0, 0.120, 0.26, Wave::Triangle),
    };
    encode_wav_i16(&samples, SR)
}

#[derive(Clone, Copy)]
enum Wave {
    Sine,
    Triangle,
}

fn osc(wave: Wave, phase: f32) -> f32 {
    match wave {
        Wave::Sine => phase.sin(),
        Wave::Triangle => {
            let p = (phase / TAU).rem_euclid(1.0);
            4.0 * (p - 0.5).abs() - 1.0
        }
    }
}

fn synth_chirp(sr: u32, f0: f32, f1: f32, dur_s: f32, amp: f32, wave: Wave) -> Vec<f32> {
    let n = ((sr as f32) * dur_s).round() as usize;
    let mut out = Vec::with_capacity(n);
    let mut phase = 0.0_f32;
    for i in 0..n {
        let u = i as f32 / n.max(1) as f32;
        let freq = f0 + (f1 - f0) * (u * u * (3.0 - 2.0 * u));
        phase += TAU * freq / sr as f32;
        let attack = (u / 0.08).min(1.0);
        let decay = (1.0 - u).powf(1.6);
        out.push(osc(wave, phase) * amp * attack * decay);
    }
    out
}

fn synth_two_tone(
    sr: u32,
    f1: f32,
    f2: f32,
    d1: f32,
    d2: f32,
    amp: f32,
    wave: Wave,
) -> Vec<f32> {
    let mut a = synth_chirp(sr, f1, f1 * 1.02, d1, amp, wave);
    let b = synth_chirp(sr, f2, f2, d2, amp, wave);
    let overlap = ((sr as f32) * 0.012) as usize;
    let start = a.len().saturating_sub(overlap);
    let total = start + b.len();
    a.resize(total, 0.0);
    for (i, sample) in b.into_iter().enumerate() {
        a[start + i] = (a[start + i] + sample).clamp(-1.0, 1.0);
    }
    a
}

fn synth_click(sr: u32, freq: f32, dur_s: f32, amp: f32) -> Vec<f32> {
    let n = ((sr as f32) * dur_s).round() as usize;
    let mut out = Vec::with_capacity(n);
    let mut phase = 0.0_f32;
    for i in 0..n {
        let u = i as f32 / n.max(1) as f32;
        let f = freq * (1.0 - 0.55 * u);
        phase += TAU * f / sr as f32;
        let env = (-u * 14.0).exp() * (u / 0.04).min(1.0);
        out.push(phase.sin() * amp * env);
    }
    out
}

fn synth_woodblock(sr: u32, freq: f32, dur_s: f32, amp: f32) -> Vec<f32> {
    let n = ((sr as f32) * dur_s).round() as usize;
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let t = i as f32 / sr as f32;
        let u = i as f32 / n.max(1) as f32;
        let attack = (u / 0.03).min(1.0);
        let env1 = (-t * 58.0).exp();
        let env2 = (-t * 145.0).exp();
        let sig = (TAU * freq * t).sin() * env1 + 0.42 * (TAU * freq * 2.76 * t).sin() * env2;
        out.push((sig * amp * attack).clamp(-1.0, 1.0));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resample_48k_to_16k_preserves_length_and_signal() {
        let src_rate = 48_000;
        let src: Vec<f32> = (0..4800)
            .map(|i| (TAU * 440.0 * (i as f32 / src_rate as f32)).sin() * 0.5)
            .collect();
        let dst = resample_mono(&src, src_rate, 16_000);
        assert_eq!(dst.len(), 1600);
        let meter = measure_meter(&dst);
        assert!(meter.rms > 0.25);
        assert!(has_acoustic_activity(&dst));
    }

    #[test]
    fn silence_gate_rejects_flat_and_accepts_speech() {
        let silent = vec![0.0001_f32; 8000];
        assert!(!has_acoustic_activity(&silent));

        let mut speech = vec![0.0002_f32; 8000];
        for (i, s) in speech[1600..6400].iter_mut().enumerate() {
            *s = (TAU * 300.0 * (i as f32 / 16_000.0)).sin() * 0.05;
        }
        assert!(has_acoustic_activity(&speech));
    }

    #[test]
    fn wav_roundtrip_and_sound_themes_valid() {
        for theme in SoundTheme::ALL {
            for cue in [
                SoundCue::Start,
                SoundCue::Stop,
                SoundCue::Cancel,
                SoundCue::Done,
                SoundCue::Error,
            ] {
                let wav = synthesize_cue_wav(theme, cue);
                let (pcm, sr) = decode_wav_i16(&wav).expect("valid synthesized wav");
                assert_eq!(sr, 44_100);
                assert!(!pcm.is_empty());
            }
        }
    }
}
