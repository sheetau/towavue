//! Four live bands from the stereo float frames submitted to WASAPI.
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

/// One independent snapshot per playback generation. The bits are the entire
/// payload, so neither thread needs to wait for the other or publish PCM.
#[derive(Default)]
pub(super) struct Levels {
    requested: AtomicBool,
    packed: AtomicU32,
}

impl Levels {
    pub(super) fn read(&self) -> [f32; 4] {
        self.requested.store(true, Ordering::Relaxed);
        self.packed
            .load(Ordering::Relaxed)
            .to_le_bytes()
            .map(|v| f32::from(v) / 255.)
    }
}

// Second-order Butterworth low/high pair. Sharing the denominator lets both
// outputs use the same two delays per channel. Their squared gains sum to one.
struct Split {
    low: f64,
    high: f64,
    a1: f64,
    a2: f64,
    delay: [[f64; 2]; 2],
}

impl Split {
    fn new(normalized: f64) -> Self {
        let k = (std::f64::consts::PI * normalized).tan();
        let damping = std::f64::consts::SQRT_2 * k;
        let high = 1. / (1. + damping + k * k);
        Self {
            low: k * k * high,
            high,
            a1: 2. * (k * k - 1.) * high,
            a2: (1. - damping + k * k) * high,
            delay: [[0.; 2]; 2],
        }
    }

    fn apply(&mut self, channel: usize, input: f64) -> (f64, f64) {
        let [a, b] = self.delay[channel];
        let next = input - self.a1 * a - self.a2 * b;
        self.delay[channel] = [next, a];
        (
            self.low * (next + b + 2. * a),
            self.high * (next + b - 2. * a),
        )
    }
}

pub(super) struct Analyzer {
    splits: [Split; 3],
    energy: [f64; 4],
    window: usize,
    frames: usize,
    remaining: usize,
}

impl Analyzer {
    pub(super) fn new(rate: u32) -> Self {
        // Equal log spans from 20 Hz to 20 kHz, or to Nyquist at lower
        // sample rates. The outer bands retain the full signal tails.
        let rate = f64::from(rate.max(1));
        let upper = (rate * 0.5).min(20_000.);
        let lower = 20_f64.min(upper / 10.);
        let ratio = (upper / lower).sqrt().sqrt();
        Self {
            splits: std::array::from_fn(|i| Split::new(lower * ratio.powi(i as i32 + 1) / rate)),
            energy: [0.; 4],
            window: (rate / 50.).round().max(1.) as usize,
            frames: 0,
            remaining: 0,
        }
    }

    pub(super) fn observe(&mut self, levels: &Levels, pcm: &[u8]) {
        if levels.requested.swap(false, Ordering::Relaxed) {
            self.remaining = 5 * self.window;
        }
        if self.remaining == 0 {
            return;
        }
        for stereo in pcm.as_chunks::<8>().0 {
            for (channel, bytes) in stereo.as_chunks::<4>().0.iter().enumerate() {
                let sample = f32::from_le_bytes(*bytes);
                let mut high = if sample.is_finite() {
                    f64::from(sample)
                } else {
                    0.
                };
                for (split, energy) in self.splits.iter_mut().zip(&mut self.energy) {
                    let (low, rest) = split.apply(channel, high);
                    *energy += low * low;
                    high = rest;
                }
                self.energy[3] += high * high;
            }
            self.frames += 1;
            if self.frames == self.window {
                // Stereo RMS in dBFS, with a quiet floor and headroom for peaks.
                let bands = self.energy.map(|energy| {
                    let power = energy / (2 * self.window) as f64;
                    let db = 10. * power.max(1e-6).log10();
                    ((db + 60.) / 54. * 255.).round() as u8
                });
                levels
                    .packed
                    .store(u32::from_le_bytes(bands), Ordering::Relaxed);
                self.frames = 0;
                self.energy = [0.; 4];
                for split in &mut self.splits {
                    for delay in &mut split.delay {
                        if delay.iter().all(|x| x.abs() < 1e-20) {
                            *delay = [0.; 2];
                        }
                    }
                }
            }
            self.remaining -= 1;
            if self.remaining == 0 {
                levels.packed.store(0, Ordering::Relaxed);
                self.frames = 0;
                self.energy = [0.; 4];
                for split in &mut self.splits {
                    split.delay = [[0.; 2]; 2];
                }
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(rate: u32, hz: f32, gain: f32) -> Vec<u8> {
        (0..rate / 5)
            .flat_map(|i| {
                let s = gain * (std::f32::consts::TAU * hz * i as f32 / rate as f32).sin();
                [s, -s].into_iter().flat_map(f32::to_le_bytes)
            })
            .collect()
    }

    #[test]
    fn opposite_phase_channels_retain_band_energy_across_device_writes() {
        for rate in [44100, 48000, 96000] {
            for (index, hz) in [50., 250., 1500., 8000.].into_iter().enumerate() {
                let mut analyzer = Analyzer::new(rate);
                let levels = Levels::default();
                let measure = |analyzer: &mut Analyzer, gain| {
                    for chunk in tone(rate, hz, gain).chunks(317 * 8) {
                        levels.read();
                        analyzer.observe(&levels, chunk);
                    }
                    levels.read()
                };
                let loud = measure(&mut analyzer, 0.5);
                let quiet = measure(&mut analyzer, 0.05);
                assert!(loud[index] > 0.9, "{loud:?}");
                for (i, v) in loud.iter().enumerate() {
                    assert!(i == index || loud[index] > v + 0.18, "{loud:?}");
                }
                assert!((loud[index] - quiet[index] - 20. / 54.).abs() < 0.02);
            }
        }
    }

    #[test]
    fn hidden_meter_stops_and_silence_clears_history() {
        let levels = Levels::default();
        let mut analyzer = Analyzer::new(48000);
        let pcm = tone(48000, 250., 0.5);
        analyzer.observe(&levels, &pcm[..960 * 8]);
        assert_eq!(levels.read(), [0.; 4]);
        analyzer.observe(&levels, &pcm[..960 * 8]);
        assert!(levels.read()[1] > 0.8);
        analyzer.observe(&levels, &[0; 960 * 8 * 4]);
        assert_eq!(levels.read(), [0.; 4]);
        analyzer.observe(&levels, &pcm);
        assert_eq!(analyzer.remaining, 0);
        assert_eq!(levels.read(), [0.; 4]);
    }
}
