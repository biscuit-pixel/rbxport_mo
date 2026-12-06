//! The master compressor a rendered set goes through before the limiter.
//!
//! Feed-forward, stereo-linked (both sides get the same gain, so the image
//! does not wander), with a soft knee. The detector follows the louder side's
//! level in dB with separate attack and release; the gain it computes is
//! applied to both channels. Offline only: it runs in the render, never in the
//! audio callback, so it can afford `powf` per frame.

/// What the compressor is set to. Plain values: a render reads them once.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CompressorSettings {
    pub enabled: bool,
    /// Where it starts working, in dBFS.
    pub threshold_db: f32,
    /// How much it holds back above the threshold: 4.0 is 4:1.
    pub ratio: f32,
    pub attack_ms: f32,
    pub release_ms: f32,
    /// Gain after compression, to bring the level back up.
    pub makeup_db: f32,
    /// How wide the soft knee is, in dB around the threshold.
    pub knee_db: f32,
}

impl Default for CompressorSettings {
    /// Gentle glue for a DJ mix: 2:1 from −14 dBFS, slow enough to leave kicks
    /// their punch.
    fn default() -> Self {
        Self {
            enabled: true,
            threshold_db: -14.0,
            ratio: 2.0,
            attack_ms: 20.0,
            release_ms: 200.0,
            makeup_db: 2.0,
            knee_db: 6.0,
        }
    }
}

impl CompressorSettings {
    /// The settings, held inside the ranges the interface offers.
    #[must_use]
    pub fn clamped(self) -> Self {
        let fin = |v: f32, lo: f32, hi: f32, d: f32| if v.is_finite() { v.clamp(lo, hi) } else { d };
        let d = Self::default();
        Self {
            enabled: self.enabled,
            threshold_db: fin(self.threshold_db, -60.0, 0.0, d.threshold_db),
            ratio: fin(self.ratio, 1.0, 20.0, d.ratio),
            attack_ms: fin(self.attack_ms, 0.1, 200.0, d.attack_ms),
            release_ms: fin(self.release_ms, 5.0, 2_000.0, d.release_ms),
            makeup_db: fin(self.makeup_db, -12.0, 24.0, d.makeup_db),
            knee_db: fin(self.knee_db, 0.0, 24.0, d.knee_db),
        }
    }

    /// The gain reduction, in dB (zero or negative), for a level in dBFS.
    #[must_use]
    pub fn reduction_db(&self, level_db: f32) -> f32 {
        let over = level_db - self.threshold_db;
        let slope = 1.0 / self.ratio - 1.0;
        let half = self.knee_db / 2.0;
        if self.knee_db > 0.0 && over.abs() <= half {
            // The quadratic that joins the two straight lines smoothly.
            slope * (over + half).powi(2) / (2.0 * self.knee_db)
        } else if over > 0.0 {
            slope * over
        } else {
            0.0
        }
    }
}

/// One stream's compressor state.
#[derive(Debug)]
pub struct Compressor {
    settings: CompressorSettings,
    attack: f32,
    release: f32,
    /// The detector's level in dBFS.
    level_db: f32,
    /// The deepest reduction seen, for the render's report.
    deepest_db: f32,
}

const FLOOR_DB: f32 = -120.0;

impl Compressor {
    #[must_use]
    pub fn new(rate: u32, settings: CompressorSettings) -> Self {
        let settings = settings.clamped();
        let coefficient = |ms: f32| (-1.0 / (ms / 1_000.0 * rate as f32)).exp();
        Self {
            attack: coefficient(settings.attack_ms),
            release: coefficient(settings.release_ms),
            settings,
            level_db: FLOOR_DB,
            deepest_db: 0.0,
        }
    }

    /// The most it has turned the set down by, in dB (zero or negative).
    #[must_use]
    pub fn deepest_reduction_db(&self) -> f32 {
        self.deepest_db
    }

    /// Runs interleaved stereo through, in place.
    pub fn process(&mut self, out: &mut [f32]) {
        if !self.settings.enabled {
            return;
        }
        let makeup = 10.0_f32.powf(self.settings.makeup_db / 20.0);
        for frame in out.chunks_exact_mut(2) {
            let peak = frame[0].abs().max(frame[1].abs());
            let input_db = if peak > 1e-6 { 20.0 * peak.log10() } else { FLOOR_DB };
            let coefficient = if input_db > self.level_db { self.attack } else { self.release };
            self.level_db = input_db + coefficient * (self.level_db - input_db);
            let reduction = self.settings.reduction_db(self.level_db);
            self.deepest_db = self.deepest_db.min(reduction);
            let gain = 10.0_f32.powf(reduction / 20.0) * makeup;
            frame[0] *= gain;
            frame[1] *= gain;
        }
    }
}

#[cfg(test)]
#[allow(clippy::float_cmp, reason = "exact values are the point of these checks")]
mod tests {
    use super::*;

    #[test]
    fn the_curve_is_flat_below_and_slopes_above_the_threshold() {
        let s = CompressorSettings { knee_db: 0.0, threshold_db: -20.0, ratio: 4.0, ..CompressorSettings::default() };
        assert_eq!(s.reduction_db(-30.0), 0.0);
        // 8 dB over at 4:1 comes out 2 dB over: 6 dB of reduction.
        assert!((s.reduction_db(-12.0) + 6.0).abs() < 1e-4);
        // The knee joins the two without a step.
        let soft = CompressorSettings { knee_db: 6.0, ..s };
        assert!(soft.reduction_db(-23.0).abs() < 1e-4);
        assert!((soft.reduction_db(-17.0) - s.reduction_db(-17.0)).abs() < 1e-4);
    }

    #[test]
    fn a_loud_signal_is_turned_down_and_a_quiet_one_is_left() {
        let settings = CompressorSettings { makeup_db: 0.0, ..CompressorSettings::default() };
        let mut loud = vec![0.9_f32; 44_100 * 2];
        let mut c = Compressor::new(44_100, settings);
        c.process(&mut loud);
        assert!(loud[loud.len() - 1] < 0.6, "settled at {}", loud[loud.len() - 1]);
        assert!(c.deepest_reduction_db() < -3.0);

        let mut quiet = vec![0.05_f32; 44_100 * 2];
        Compressor::new(44_100, settings).process(&mut quiet);
        assert!((quiet[quiet.len() - 1] - 0.05).abs() < 1e-4);
    }

    #[test]
    fn off_is_untouched() {
        let mut buf = vec![0.9_f32; 64];
        Compressor::new(44_100, CompressorSettings { enabled: false, ..CompressorSettings::default() }).process(&mut buf);
        assert!(buf.iter().all(|s| *s == 0.9));
    }
}
