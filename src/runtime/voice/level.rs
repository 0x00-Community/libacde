use super::mic;

const WINDOW: usize = mic::RATE as usize / 20;
const FLOOR_DB: f64 = -60.0;
const ATTACK: f64 = 0.6;
const RELEASE: f64 = 0.25;

#[derive(Default)]
pub(super) struct Level {
    sum: f64,
    count: usize,
    smoothed: f64,
}

impl Level {
    pub(super) fn feed(&mut self, pcm: &[u8], mut each: impl FnMut(f64)) {
        for sample in pcm.chunks_exact(2) {
            let value = f64::from(i16::from_le_bytes([sample[0], sample[1]])) / 32768.0;
            self.sum += value * value;
            self.count += 1;
            if self.count == WINDOW {
                each(self.close_window());
            }
        }
    }

    fn close_window(&mut self) -> f64 {
        let rms = (self.sum / self.count as f64).sqrt();
        (self.sum, self.count) = (0.0, 0);
        let level = loudness(rms);
        let rate = if level > self.smoothed { ATTACK } else { RELEASE };
        self.smoothed += (level - self.smoothed) * rate;
        self.smoothed
    }
}

fn loudness(rms: f64) -> f64 {
    if rms <= 0.0 {
        return 0.0;
    }
    ((20.0 * rms.log10() - FLOOR_DB) / -FLOOR_DB).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pcm(amplitude: i16, samples: usize) -> Vec<u8> {
        (0..samples).flat_map(|i| if i % 2 == 0 { amplitude } else { -amplitude }.to_le_bytes()).collect()
    }

    fn levels(level: &mut Level, chunks: &[Vec<u8>]) -> Vec<f64> {
        let mut out = Vec::new();
        for chunk in chunks {
            level.feed(chunk, |value| out.push(value));
        }
        out
    }

    #[test]
    fn one_level_per_50_ms_of_audio_whatever_the_chunk_size() {
        let mut level = Level::default();
        let twenty_ms = pcm(1000, 320);
        assert_eq!(levels(&mut level, &vec![twenty_ms; 10]).len(), 4, "200 ms of 20 ms chunks");
        assert_eq!(levels(&mut level, &[pcm(1000, 3 * WINDOW)]).len(), 3, "one chunk of 150 ms");
    }

    #[test]
    fn silence_is_zero_full_scale_is_one_and_loudness_is_logarithmic() {
        assert_eq!(loudness(0.0), 0.0);
        assert_eq!(loudness(1.0), 1.0);
        assert!((loudness(0.001) - 0.0).abs() < 1e-9, "-60 dBFS is the floor");
        assert!((loudness(0.01) - 1.0 / 3.0).abs() < 1e-9, "-40 dBFS");
        assert!((loudness(0.1) - 2.0 / 3.0).abs() < 1e-9, "-20 dBFS");
    }

    #[test]
    fn the_level_rises_fast_and_falls_slowly() {
        let mut level = Level::default();
        let loud = levels(&mut level, &[pcm(i16::MAX, 2 * WINDOW)]);
        assert!(loud[0] >= 0.5 && loud[1] > loud[0] && loud[1] <= 1.0, "{loud:?}");
        let quiet = levels(&mut level, &[pcm(0, 3 * WINDOW)]);
        assert!(quiet[0] > 0.5 && quiet[0] < loud[1], "one quiet window only lowers it: {quiet:?}");
        assert!(quiet.windows(2).all(|w| w[1] < w[0]), "{quiet:?}");
    }
}
