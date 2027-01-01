//! RMS level meter mapped from dB to `0.0..=1.0` with a noise-floor gate.
//!
//! Runs strictly outside the audio callback.

/// Converts mono PCM chunks into a smoothed normalized level in `0.0..=1.0`.
pub struct LevelMeter {
    window_samples: usize,
    sum_sq: f64,
    count: usize,
    noise_floor_db: f32,
    ceiling_db: f32,
    current: f32,
    attack: f32,
    release: f32,
}

impl LevelMeter {
    /// Create a meter with a 20 ms window at `sample_rate`.
    pub fn new(sample_rate: u32, noise_floor_db: f32) -> Self {
        let window_samples = ((sample_rate as usize) * 20 / 1000).max(1);
        Self {
            window_samples,
            sum_sq: 0.0,
            count: 0,
            noise_floor_db,
            ceiling_db: -6.0,
            current: 0.0,
            attack: 0.65,
            release: 0.25,
        }
    }

    /// Feed mono samples and emit a smoothed level each time a 20 ms window completes.
    pub fn push(&mut self, samples: &[f32]) -> Option<f32> {
        let mut emitted = None;
        for &s in samples {
            let v = s as f64;
            self.sum_sq += v * v;
            self.count += 1;
            if self.count >= self.window_samples {
                let rms = (self.sum_sq / self.count as f64).sqrt() as f32;
                let target = rms_to_normalized(rms, self.noise_floor_db, self.ceiling_db);
                let coeff = if target > self.current {
                    self.attack
                } else {
                    self.release
                };
                self.current += (target - self.current) * coeff;
                if self.current < 0.001 && target == 0.0 {
                    self.current = 0.0;
                }
                emitted = Some(self.current);
                self.sum_sq = 0.0;
                self.count = 0;
            }
        }
        emitted
    }

    /// Reset internal accumulator and smoothed level.
    pub fn reset(&mut self) {
        self.sum_sq = 0.0;
        self.count = 0;
        self.current = 0.0;
    }

    /// Current smoothed level in `0.0..=1.0`.
    pub fn current(&self) -> f32 {
        self.current
    }
}

fn rms_to_normalized(rms: f32, noise_floor_db: f32, ceiling_db: f32) -> f32 {
    if rms <= 1e-6 {
        return 0.0;
    }
    let db = 20.0 * rms.log10();
    if db <= noise_floor_db {
        return 0.0;
    }
    let span = (ceiling_db - noise_floor_db).max(1.0);
    ((db - noise_floor_db) / span).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silence_stays_at_zero() {
        let mut meter = LevelMeter::new(16_000, -50.0);
        let silence = vec![0.0_f32; 640];
        let level = meter.push(&silence).expect("window should emit");
        assert_eq!(level, 0.0);
    }

    #[test]
    fn loud_signal_rises_above_zero_and_decays() {
        let mut meter = LevelMeter::new(16_000, -50.0);
        let loud = vec![0.25_f32; 320];
        let level = meter.push(&loud).expect("window should emit");
        assert!(level > 0.3, "expected level > 0.3, got {level}");

        let silence = vec![0.0_f32; 320];
        let after = meter.push(&silence).expect("window should emit");
        assert!(after < level, "expected decay: {after} < {level}");
    }
}
