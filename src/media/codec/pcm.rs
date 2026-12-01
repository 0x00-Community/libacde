use super::Sound;

#[derive(Clone, Copy, Debug)]
pub(super) struct Clock {
    base: i64,
    frames: u64,
    rate: u32,
}

impl Clock {
    pub(super) fn new(base: i64, rate: u32) -> Self {
        Self { base, frames: 0, rate: rate.max(1) }
    }

    pub(super) fn at(&self, frames: u64) -> i64 {
        let offset = i128::from(frames) * 1_000_000 / i128::from(self.rate);
        self.base.saturating_add(i64::try_from(offset).unwrap_or(i64::MAX))
    }

    pub(super) fn now(&self) -> i64 {
        self.at(self.frames)
    }

    pub(super) fn advance(&mut self, frames: u64) -> (i64, i64) {
        let start = self.now();
        self.frames += frames;
        (start, self.now())
    }
}

pub(super) struct Decoded {
    clock: Option<Clock>,
    first: Option<i64>,
    skip: u32,
    pre_skip: u32,
}

impl Decoded {
    pub(super) fn new(pre_skip: u32) -> Self {
        Self { clock: None, first: None, skip: pre_skip, pre_skip }
    }

    pub(super) fn chunk(&mut self, timestamp: i64) {
        if self.clock.is_none() {
            self.first.get_or_insert(timestamp);
        }
    }

    pub(super) fn sound(&mut self, interleaved: &[f32], rate: u32, channels: u32) -> Option<Sound> {
        let width = channels.max(1) as usize;
        let total = interleaved.len() / width;
        if total == 0 {
            return None;
        }
        let base = self.first?;
        let clock = self.clock.get_or_insert_with(|| Clock::new(base, rate));
        let dropped = (self.skip as usize).min(total);
        self.skip -= dropped as u32;
        clock.advance(dropped as u64);
        let frames = total - dropped;
        if frames == 0 {
            return None;
        }
        let (timestamp, _) = clock.advance(frames as u64);
        Some(Sound { timestamp, sample_rate: rate, channels, frames: frames as u32, planar: planar(&interleaved[dropped * width..total * width], width) })
    }

    pub(super) fn reset(&mut self) {
        self.clock = None;
        self.first = None;
        self.skip = self.pre_skip;
    }
}

pub(super) fn planar(interleaved: &[f32], channels: usize) -> Vec<f32> {
    let frames = interleaved.len() / channels.max(1);
    let mut planar = vec![0f32; frames * channels];
    for (i, frame) in interleaved.chunks_exact(channels).enumerate() {
        for (c, sample) in frame.iter().enumerate() {
            planar[c * frames + i] = *sample;
        }
    }
    planar
}

pub(super) fn interleaved(planar: &[f32], channels: usize, frames: usize) -> Vec<f32> {
    let mut out = Vec::with_capacity(frames * channels);
    for i in 0..frames {
        for c in 0..channels {
            out.push(planar[c * frames + i]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clock_counts_frames_from_the_first_chunk_and_drops_the_pre_skip() {
        let mut decoded = Decoded::new(312);
        decoded.chunk(-500);
        decoded.chunk(13_000);
        let first = decoded.sound(&vec![0.25; 960], 48_000, 1).expect("a sound");
        assert_eq!((first.timestamp, first.frames), (-500 + 6_500, 648));
        let second = decoded.sound(&vec![0.5; 960], 48_000, 1).expect("a sound");
        assert_eq!(second.timestamp, -500 + 20_000);
        decoded.reset();
        assert!(decoded.sound(&[0.0; 4], 48_000, 1).is_none());
    }

    #[test]
    fn planar_and_interleaved_are_inverses() {
        let samples = [1.0, -1.0, 2.0, -2.0, 3.0, -3.0];
        let split = planar(&samples, 2);
        assert_eq!(split, [1.0, 2.0, 3.0, -1.0, -2.0, -3.0]);
        assert_eq!(interleaved(&split, 2, 3), samples);
    }
}
