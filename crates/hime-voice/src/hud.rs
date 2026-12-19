//! Fixed-timestep 240 Hz WaveMatrix HUD physics & lifecycle model.
//!
//! Steps a braided pair of voice-driven oscilloscope traces with spring-damped
//! amplitude, phosphor persistence, auto-level gain tracking, and smooth phase
//! transitions (Recording -> Processing [Flow/Sweep/Pulse] -> Done / Failed).

use std::f32::consts::{PI, TAU};

use serde::{Deserialize, Serialize};

use crate::settings::HudProcessingStyle;

pub const DEFAULT_COLUMNS: usize = 43;
pub const DEFAULT_ROWS: usize = 9;
pub const PLATE_HEIGHT: f32 = 26.0;
pub const RECORDING_WIDTH: f32 = 112.0;
pub const PROCESSING_WIDTH: f32 = 76.0;
const STEP_DT: f32 = 1.0 / 240.0;
const HISTORY_LEN: usize = 512;
const SILENT_DBFS: f32 = -120.0;
const SPEEDS: [f32; 4] = [0.8, 1.25, 1.85, 2.6];
const BASE_WEIGHTS: [f32; 4] = [0.55, 0.42, 0.30, 0.20];
const SPATIAL: [f32; 4] = [1.4, 2.4, 3.8, 5.6];

/// Lifecycle phase of the floating voice HUD.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HudPhase {
    #[default]
    Hidden,
    Recording,
    Processing,
    Done,
    Failed,
}

/// Snapshot of one rendered HUD frame passed across FFI to the native macOS
/// overlay renderer at up to 120 Hz.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HudFrame {
    pub phase: HudPhase,
    pub visible: bool,
    pub active: bool,
    pub holding: bool,
    pub width: f32,
    pub height: f32,
    pub opacity: f32,
    pub scale: f32,
    pub glow: f32,
    pub live: f32,
    pub cool: f32,
    pub fail: f32,
    pub done: f32,
    pub level: f32,
    pub clock: f32,
    pub columns: usize,
    pub rows: usize,
    /// Row-major `columns * rows` normalized dot brightness (`0..=255`).
    pub brightness: Vec<u8>,
    /// Row-major `columns * rows` normalized dot freshness (`0..=255`).
    pub freshness: Vec<u8>,
}

/// Events driving the HUD state machine.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum HudEvent {
    Reset,
    Start { holding: bool },
    Holding { holding: bool },
    Meter { dbfs: f32 },
    Processing,
    Done,
    Failed,
    Cancel,
    DemoVoice { enabled: bool },
}

/// Deterministic 240 Hz WaveMatrix simulator owned by `VoiceHost`.
pub struct WaveMatrixEngine {
    phase: HudPhase,
    processing_style: HudProcessingStyle,
    holding: bool,
    demo_voice: bool,
    demo_time: f32,
    phase_clock: f32,
    loudness_dbfs: f32,
    auto_peak_db: f32,
    accumulator: f32,

    // Smooth visual envelope & capsule pose springs
    opacity: f32,
    width: f32,
    width_vel: f32,
    scale: f32,
    live: f32,
    cool: f32,
    fail: f32,
    done: f32,

    // Voice & braided trace state
    voice_level: f32,
    reservoir: f32,
    energy: f32,
    envelope: f32,
    amplitude: f32,
    amplitude_vel: f32,
    phases: [f32; 4],
    carrier: f32,
    history: Vec<[f32; 5]>,
    head: usize,
    phosphor: Vec<f32>,
    freshness: Vec<f32>,
}

impl Default for WaveMatrixEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl WaveMatrixEngine {
    pub fn new() -> Self {
        let dots = DEFAULT_COLUMNS * DEFAULT_ROWS;
        Self {
            phase: HudPhase::Hidden,
            processing_style: HudProcessingStyle::Flow,
            holding: false,
            demo_voice: false,
            demo_time: 0.0,
            phase_clock: 0.0,
            loudness_dbfs: SILENT_DBFS,
            auto_peak_db: -24.0,
            accumulator: 0.0,
            opacity: 0.0,
            width: 36.0,
            width_vel: 0.0,
            scale: 0.9,
            live: 0.0,
            cool: 0.0,
            fail: 0.0,
            done: 0.0,
            voice_level: 0.0,
            reservoir: 0.0,
            energy: 0.0,
            envelope: 0.0,
            amplitude: 0.0,
            amplitude_vel: 0.0,
            phases: [0.0, 1.2, 2.5, 4.1],
            carrier: 0.0,
            history: vec![[0.0; 5]; HISTORY_LEN],
            head: 0,
            phosphor: vec![0.0; dots],
            freshness: vec![0.0; dots],
        }
    }

    pub fn set_processing_style(&mut self, style: HudProcessingStyle) {
        self.processing_style = style;
    }

    pub fn handle(&mut self, event: HudEvent) {
        match event {
            HudEvent::Reset => {
                self.phase = HudPhase::Hidden;
                self.holding = false;
                self.demo_voice = false;
                self.loudness_dbfs = SILENT_DBFS;
                self.phase_clock = 0.0;
            }
            HudEvent::Start { holding } => {
                self.phase = HudPhase::Recording;
                self.holding = holding;
                self.phase_clock = 0.0;
                self.loudness_dbfs = SILENT_DBFS;
            }
            HudEvent::Holding { holding } => {
                self.holding = holding;
            }
            HudEvent::Meter { dbfs } => {
                self.loudness_dbfs = if dbfs.is_finite() {
                    dbfs.clamp(SILENT_DBFS, 0.0)
                } else {
                    SILENT_DBFS
                };
            }
            HudEvent::Processing => {
                self.phase = HudPhase::Processing;
                self.holding = false;
                self.phase_clock = 0.0;
            }
            HudEvent::Done => {
                self.phase = HudPhase::Done;
                self.holding = false;
                self.phase_clock = 0.0;
            }
            HudEvent::Failed => {
                self.phase = HudPhase::Failed;
                self.holding = false;
                self.phase_clock = 0.0;
            }
            HudEvent::Cancel => {
                self.phase = HudPhase::Hidden;
                self.holding = false;
                self.demo_voice = false;
                self.phase_clock = 0.0;
            }
            HudEvent::DemoVoice { enabled } => {
                self.demo_voice = enabled;
                if enabled {
                    self.phase = HudPhase::Recording;
                    self.phase_clock = 0.0;
                } else {
                    self.phase = HudPhase::Hidden;
                }
            }
        }
    }

    /// Advance physics by `dt` seconds and materialize the current dot-matrix frame.
    pub fn step(&mut self, dt: f32) -> HudFrame {
        let clamped_dt = if dt.is_finite() { dt.clamp(0.0, 0.1) } else { 0.0 };
        self.accumulator += clamped_dt;
        let max_steps = 24;
        let mut steps = 0;
        while self.accumulator >= STEP_DT && steps < max_steps {
            self.tick(STEP_DT);
            self.accumulator -= STEP_DT;
            steps += 1;
        }
        if steps == 0 {
            self.tick(0.0);
        }
        self.render_frame()
    }

    fn tick(&mut self, h: f32) {
        self.phase_clock += h;
        // Auto-hide terminal Done / Failed phases after their dwell windows.
        match self.phase {
            HudPhase::Done if self.phase_clock >= 0.45 => {
                self.phase = HudPhase::Hidden;
                self.phase_clock = 0.0;
            }
            HudPhase::Failed if self.phase_clock >= 0.65 => {
                self.phase = HudPhase::Hidden;
                self.phase_clock = 0.0;
            }
            _ => {}
        }

        let visible = self.phase != HudPhase::Hidden;
        let target_opacity = if visible { 1.0 } else { 0.0 };
        let target_scale = if visible { 1.0 } else { 0.9 };
        let target_width = match self.phase {
            HudPhase::Hidden => 36.0,
            HudPhase::Recording => RECORDING_WIDTH,
            HudPhase::Processing | HudPhase::Done | HudPhase::Failed => PROCESSING_WIDTH,
        };
        let target_live = if self.phase == HudPhase::Recording { 1.0 } else { 0.0 };
        let target_cool = if self.phase == HudPhase::Processing { 1.0 } else { 0.0 };
        let target_fail = if self.phase == HudPhase::Failed { 1.0 } else { 0.0 };
        let target_done = if self.phase == HudPhase::Done { 1.0 } else { 0.0 };

        if h > 0.0 {
            let follow = |v: &mut f32, target: f32, tau: f32| {
                *v += (target - *v) * (1.0 - (-h / tau).exp());
            };
            follow(&mut self.opacity, target_opacity, if visible { 0.045 } else { 0.08 });
            follow(&mut self.scale, target_scale, 0.07);
            follow(&mut self.live, target_live, 0.08);
            follow(&mut self.cool, target_cool, 0.09);
            follow(&mut self.fail, target_fail, 0.06);
            follow(&mut self.done, target_done, 0.06);

            // Slightly underdamped spring for capsule width morphing.
            let w_freq = TAU * 4.2;
            let zeta = 0.78;
            self.width_vel += (-w_freq * w_freq * (self.width - target_width)
                - 2.0 * zeta * w_freq * self.width_vel)
                * h;
            self.width = (self.width + self.width_vel * h).clamp(28.0, 160.0);

            // Compute normalized 0..1 voice level with auto-leveling noise floor.
            let raw_db = if self.demo_voice && self.phase == HudPhase::Recording {
                self.demo_time += h;
                demo_loudness(self.demo_time)
            } else if self.phase == HudPhase::Recording {
                self.loudness_dbfs
            } else {
                SILENT_DBFS
            };

            let noise_floor = -60.0;
            if raw_db > self.auto_peak_db {
                self.auto_peak_db = raw_db;
            } else {
                self.auto_peak_db = (self.auto_peak_db - 10.0 * h).max(-28.0);
            }
            let ceiling = self.auto_peak_db.max(noise_floor + 18.0);
            let raw_level = ((raw_db - noise_floor) / (ceiling - noise_floor)).clamp(0.0, 1.0);

            let lv_tau = if raw_level > self.voice_level { 0.035 } else { 0.095 };
            follow(&mut self.voice_level, raw_level, lv_tau);
            self.reservoir += (1.75 * self.voice_level * self.voice_level - self.reservoir / 1.8) * h;
            self.energy = 1.0 - (-self.reservoir * 1.45).exp();

            let env_tau = if self.voice_level > self.envelope { 0.022 } else { 0.15 };
            follow(&mut self.envelope, self.voice_level, env_tau);
            let a_freq = TAU * 6.5;
            let a_zeta = 0.52;
            self.amplitude_vel += (-a_freq * a_freq * (self.amplitude - self.envelope)
                - 2.0 * a_zeta * a_freq * self.amplitude_vel)
                * h;
            self.amplitude += self.amplitude_vel * h;

            let go = 0.6 + 1.1 * (self.envelope * 1.6).min(1.0);
            for (phase, speed_hz) in self.phases.iter_mut().zip(SPEEDS) {
                *phase = (*phase + h * TAU * speed_hz * go) % TAU;
            }
            let carrier_hz = 0.14 + 0.65 * self.live * (0.25 + 0.75 * self.envelope) + 0.45 * self.cool;
            self.carrier = (self.carrier + h * TAU * carrier_hz) % TAU;

            let amp = self.amplitude.max(0.0) * self.live;
            let mut slot = [0.0; 5];
            slot[0] = amp;
            for (c, w) in BASE_WEIGHTS.into_iter().enumerate() {
                slot[1 + c] = amp * w;
            }
            self.history[self.head] = slot;
            self.head = (self.head + 1) % HISTORY_LEN;

            self.update_dot_field(h);
        }
    }

    fn past(&self, delay_s: f32, channel: usize) -> f32 {
        let d = (delay_s / STEP_DT).min((HISTORY_LEN - 2) as f32).max(0.0);
        let i = d.floor() as usize;
        let k = d - i as f32;
        let a = (self.head + 2 * HISTORY_LEN - 1 - i) % HISTORY_LEN;
        let b = (a + HISTORY_LEN - 1) % HISTORY_LEN;
        self.history[a][channel] * (1.0 - k) + self.history[b][channel] * k
    }

    fn update_dot_field(&mut self, h: f32) {
        let cols = DEFAULT_COLUMNS;
        let rows = DEFAULT_ROWS;
        let pitch = 2.6_f32;
        let half_cols = (cols as f32 - 1.0) * 0.5;
        let half_rows = (rows as f32 - 1.0) * 0.5;
        let decay = (-h / 0.28).exp();
        let fresh_decay = (-h / 0.11).exp();

        for j in 0..rows {
            let y_norm = (j as f32 - half_rows) / half_rows.max(1.0);
            for i in 0..cols {
                let idx = j * cols + i;
                let x_pt = (i as f32 - half_cols) * pitch;
                let u = (i as f32 / (cols as f32 - 1.0)).clamp(0.0, 1.0);
                let dist_center = x_pt.abs();
                let delay = dist_center / 150.0;

                // Recording dual-braid oscilloscope traces
                let mut rec_power = 0.0_f32;
                if self.live > 0.01 {
                    let amp = self.past(delay, 0);
                    let mut wave = 0.0_f32;
                    for c in 0..4 {
                        let a = self.past(delay, 1 + c);
                        wave += a * (self.phases[c] - x_pt * 0.06 * SPATIAL[c]).sin();
                    }
                    let helix = (u * TAU * 1.6 - self.carrier).sin();
                    let braid_a = (0.14 * helix + 0.72 * wave).clamp(-0.95, 0.95);
                    let braid_b = (-0.14 * helix - 0.55 * wave).clamp(-0.95, 0.95);
                    let d1 = (y_norm - braid_a).abs();
                    let d2 = (y_norm - braid_b).abs();
                    let line_w = 0.26 + 0.18 * amp;
                    let g1 = (-(d1 / line_w).powi(2)).exp();
                    let g2 = (-(d2 / line_w).powi(2)).exp() * 0.78;
                    let edge_taper = (1.0 - (2.0 * u - 1.0).abs().powf(2.6)).max(0.0);
                    rec_power = g1.max(g2) * (0.28 + 0.72 * amp.sqrt()) * edge_taper * self.live;
                }

                // Processing indicator animation (Flow / Sweep / Pulse)
                let mut work_power = 0.0_f32;
                if self.cool > 0.01 {
                    let center_line = (-(y_norm / 0.34).powi(2)).exp();
                    let anim = match self.processing_style {
                        HudProcessingStyle::Flow => {
                            let wave = 0.5 + 0.5 * (TAU * (u * 1.5 - self.phase_clock * 1.4)).cos();
                            wave.powf(2.2)
                        }
                        HudProcessingStyle::Sweep => {
                            let beam = 0.5 - 0.5 * (PI * (self.phase_clock * 1.65)).cos();
                            (-((u - beam) / 0.14).powi(2)).exp()
                        }
                        HudProcessingStyle::Pulse => {
                            let r = (u - 0.5).abs() * 2.0;
                            let ring = (self.phase_clock * 1.35).fract();
                            (-((r - ring) / 0.18).powi(2)).exp() * (1.0 - ring * 0.6)
                        }
                    };
                    work_power = center_line * (0.22 + 0.78 * anim) * self.cool;
                }

                // Done / Failed terminal pulse
                let mut end_power = 0.0_f32;
                if self.done > 0.01 {
                    let wipe = (self.phase_clock / 0.32).clamp(0.0, 1.0);
                    let r = (u - 0.5).abs() * 2.0;
                    let ring = (-((r - wipe) / 0.20).powi(2)).exp();
                    end_power = ring * (-(y_norm / 0.45).powi(2)).exp() * self.done;
                }
                if self.fail > 0.01 {
                    let pulse = 0.5 + 0.5 * (self.phase_clock * TAU * 3.0).cos();
                    end_power = end_power.max((-(y_norm / 0.45).powi(2)).exp() * pulse * self.fail);
                }

                let instant = rec_power.max(work_power).max(end_power).clamp(0.0, 1.0);
                let prev = self.phosphor[idx] * decay;
                if instant > prev {
                    self.phosphor[idx] = instant;
                    self.freshness[idx] = 1.0;
                } else {
                    self.phosphor[idx] = prev;
                    self.freshness[idx] *= fresh_decay;
                }
            }
        }
    }

    fn render_frame(&self) -> HudFrame {
        let active = self.phase != HudPhase::Hidden || self.opacity > 0.01;
        let brightness = self
            .phosphor
            .iter()
            .map(|&v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
            .collect();
        let freshness = self
            .freshness
            .iter()
            .map(|&v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
            .collect();
        HudFrame {
            phase: self.phase,
            visible: self.opacity > 0.01,
            active,
            holding: self.holding && self.phase == HudPhase::Recording,
            width: self.width,
            height: PLATE_HEIGHT,
            opacity: self.opacity,
            scale: self.scale,
            glow: (self.energy * self.live + 0.35 * self.cool).clamp(0.0, 1.0),
            live: self.live,
            cool: self.cool,
            fail: self.fail,
            done: self.done,
            level: self.voice_level * self.live,
            clock: self.phase_clock,
            columns: DEFAULT_COLUMNS,
            rows: DEFAULT_ROWS,
            brightness,
            freshness,
        }
    }
}

fn demo_loudness(time: f32) -> f32 {
    const PHRASE: f32 = 2.4;
    const SPOKEN: f32 = 1.7;
    let phrase = (time / PHRASE).floor();
    let t = time - phrase * PHRASE;
    if t > SPOKEN {
        return -57.0;
    }
    let shape = (PI * t / SPOKEN).sin().powf(0.4);
    let rate = TAU * (4.3 + 0.6 * (phrase * 1.7).sin());
    let syllable = 0.5 + 0.5 * (rate * t + phrase).sin();
    let stress = 0.75 + 0.25 * (TAU * 1.1 * t + 2.0 * phrase).sin();
    let level = (0.08 + 0.82 * shape * syllable.powf(1.6) * stress).clamp(0.0, 1.0);
    -58.0 + 28.0 * level
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hud_transitions_and_dot_lighting() {
        let mut hud = WaveMatrixEngine::new();
        let f0 = hud.step(0.016);
        assert!(!f0.visible);

        hud.handle(HudEvent::Start { holding: true });
        hud.handle(HudEvent::Meter { dbfs: -18.0 });
        let mut f = hud.step(0.05);
        for _ in 0..8 {
            f = hud.step(0.02);
        }
        assert!(f.visible);
        assert!(f.holding);
        assert!(f.opacity > 0.8);
        assert!(f.brightness.iter().any(|&b| b > 40));

        hud.handle(HudEvent::Processing);
        for _ in 0..10 {
            f = hud.step(0.03);
        }
        assert_eq!(f.phase, HudPhase::Processing);
        assert!(f.width < RECORDING_WIDTH);

        hud.handle(HudEvent::Done);
        for _ in 0..30 {
            f = hud.step(0.03);
        }
        assert_eq!(f.phase, HudPhase::Hidden);
    }
}
