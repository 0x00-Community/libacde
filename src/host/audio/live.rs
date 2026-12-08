use std::sync::Arc;

use crate::media::capture::{Capture, Tap, Writer};
use crate::media::{CHANNELS, RATE};

use super::graph::{Bus, QUANTUM};
use super::mixer::MediaSource;

const KEEP: usize = RATE as usize / 50;
const TOO_LATE: usize = RATE as usize / 10;

pub struct LiveTap {
    _capture: Arc<Capture>,
    tap: Tap,
    chunk: Vec<f32>,
}

impl LiveTap {
    pub fn new(capture: Arc<Capture>) -> LiveTap {
        let tap = capture.tap();
        LiveTap { _capture: capture, tap, chunk: vec![0.0; QUANTUM * CHANNELS] }
    }

    pub fn read(&mut self, out: &mut Bus, gain: f32) {
        if self.tap.available() / CHANNELS > TOO_LATE {
            self.tap.keep_latest(KEEP * CHANNELS);
        }
        if self.tap.available() < QUANTUM * CHANNELS {
            return;
        }
        let n = self.tap.take(&mut self.chunk) / CHANNELS;
        let [left, right] = out;
        for (i, frame) in self.chunk[..n * CHANNELS].as_chunks::<CHANNELS>().0.iter().enumerate() {
            left[i] += gain * frame[0];
            right[i] += gain * frame[1];
        }
    }
}

pub struct LiveSound {
    tap: Option<LiveTap>,
    played: u64,
}

impl LiveSound {
    pub fn new(capture: Option<Arc<Capture>>) -> LiveSound {
        LiveSound { tap: capture.map(LiveTap::new), played: 0 }
    }
}

impl MediaSource for LiveSound {
    fn time(&self) -> f64 {
        self.played as f64 / f64::from(RATE)
    }

    fn seek(&mut self, _seconds: f64) {}

    fn render(&mut self, out: &mut Bus, _out_rate: f64, _speed: f64, gain: f32, _looping: bool) -> bool {
        self.played += QUANTUM as u64;
        if let Some(tap) = &mut self.tap {
            tap.read(out, gain);
        }
        false
    }
}

pub struct LiveOut {
    writer: Writer,
    position: f64,
    last: [f32; CHANNELS],
    chunk: Vec<f32>,
}

impl LiveOut {
    pub fn new(writer: Writer) -> LiveOut {
        LiveOut { writer, position: 0.0, last: [0.0; CHANNELS], chunk: Vec::with_capacity(QUANTUM * CHANNELS * 2) }
    }

    pub fn write(&mut self, input: &Bus, mono: bool, silent: bool, rate: f64) {
        let sample = |c: usize, i: usize| if silent { 0.0 } else { input[if mono { 0 } else { c }][i] };
        self.chunk.clear();
        if (rate - f64::from(RATE)).abs() < 0.5 {
            for i in 0..QUANTUM {
                self.chunk.extend((0..CHANNELS).map(|c| sample(c, i)));
            }
        } else {
            let step = rate / f64::from(RATE);
            let at = |c: usize, i: isize, last: &[f32; CHANNELS]| if i < 0 { last[c] } else { sample(c, i as usize) };
            while self.position < (QUANTUM - 1) as f64 {
                let i = self.position.floor();
                let t = (self.position - i) as f32;
                let i = i as isize;
                for c in 0..CHANNELS {
                    let (a, b) = (at(c, i, &self.last), at(c, i + 1, &self.last));
                    self.chunk.push(a + (b - a) * t);
                }
                self.position += step;
            }
            self.position -= QUANTUM as f64;
            for (c, last) in self.last.iter_mut().enumerate() {
                *last = sample(c, QUANTUM - 1);
            }
        }
        self.writer.audio(&self.chunk);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicU64;
    use std::time::{Duration, Instant};

    use crate::media::capture::{self, fake};

    use super::*;
    use crate::host::audio::graph::{Graph, Kind, NodeOp, Shared};
    use crate::host::audio::mixer::{Cmd, MediaOp, Mixer};

    fn microphone() -> Arc<Capture> {
        capture::use_fake_devices();
        let device = capture::devices().into_iter().find(|d| d.kind == capture::Kind::Microphone).unwrap();
        Arc::new(Capture::open(&device, None, None).unwrap())
    }

    fn tone(samples: &[f32]) -> (f32, f64) {
        let peak = samples.iter().fold(0f32, |a, v| a.max(v.abs()));
        let crossings = samples.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
        (peak, crossings as f64 / (samples.len() as f64 / f64::from(RATE)))
    }

    #[test]
    fn a_stream_in_a_media_element_plays_the_microphone_and_keeps_time() {
        let capture = microphone();
        let mut mixer = Mixer::default();
        let time = Arc::new(AtomicU64::new(0));
        mixer.apply(Cmd::AddMedia { media: 3, stream: Box::new(LiveSound::new(Some(capture))), time: time.clone() });
        mixer.apply(Cmd::Media { media: 3, op: MediaOp::Play });
        let mut left = Vec::new();
        let mut out = vec![0.0; 2 * QUANTUM];
        let deadline = Instant::now() + Duration::from_secs(3);
        while left.len() < RATE as usize / 4 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(3));
            mixer.render(&mut out);
            left.extend(out.as_chunks::<2>().0.iter().map(|f| f[0]).filter(|v| *v != 0.0));
        }
        let (peak, frequency) = tone(&left);
        assert!((peak - fake::LEVEL).abs() < 0.02, "peak {peak}");
        assert!((frequency - fake::TONE).abs() < 25.0, "frequency {frequency}");
        assert!(f64::from_bits(time.load(std::sync::atomic::Ordering::Acquire)) > 0.0);
    }

    #[test]
    fn a_stream_source_node_feeds_the_graph_until_it_is_detached() {
        let capture = microphone();
        let mut graph = Graph::new(f64::from(RATE), 1);
        graph.add(9, Kind::Stream, Arc::new(Shared::new(Kind::Stream)));
        graph.connect(9, 1, None);
        graph.node(9, NodeOp::Stream(Some(Box::new(LiveTap::new(capture)))));
        assert!(graph.active());
        let mut left = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(3);
        while left.len() < RATE as usize / 4 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(3));
            let mut out = [[0.0; QUANTUM]; 2];
            let mut ended = Vec::new();
            graph.render(&mut out, &mut ended);
            left.extend(out[0].iter().copied().filter(|v| *v != 0.0));
        }
        let (peak, frequency) = tone(&left);
        assert!((peak - fake::LEVEL).abs() < 0.02, "peak {peak}");
        assert!((frequency - fake::TONE).abs() < 25.0, "frequency {frequency}");
        graph.node(9, NodeOp::Stream(None));
        assert!(!graph.active());
    }

    fn bus(left: f32, right: f32) -> Bus {
        [[left; QUANTUM], [right; QUANTUM]]
    }

    #[test]
    fn a_stream_out_writes_what_reaches_it_as_48_khz_stereo() {
        let (capture, writer) = Capture::synthetic(capture::Kind::Microphone, "test");
        let mut tap = capture.tap();
        let mut out = LiveOut::new(writer);
        out.write(&bus(0.5, -0.25), false, false, f64::from(RATE));
        out.write(&bus(0.75, 0.0), true, false, f64::from(RATE));
        out.write(&bus(1.0, 1.0), false, true, f64::from(RATE));
        let mut samples = vec![0.0; tap.available()];
        assert_eq!(tap.take(&mut samples), QUANTUM * CHANNELS * 3);
        assert_eq!(&samples[..2], &[0.5, -0.25]);
        assert_eq!(&samples[QUANTUM * CHANNELS..QUANTUM * CHANNELS + 2], &[0.75, 0.75], "mono goes to both channels");
        assert!(samples[QUANTUM * CHANNELS * 2..].iter().all(|s| *s == 0.0), "a silent input writes silence");
    }

    #[test]
    fn a_stream_out_resamples_another_context_rate() {
        let (capture, writer) = Capture::synthetic(capture::Kind::Microphone, "test");
        let mut tap = capture.tap();
        let mut out = LiveOut::new(writer);
        let quanta = 441;
        for _ in 0..quanta {
            out.write(&bus(0.5, 0.5), false, false, 44_100.0);
        }
        let frames = tap.available() / CHANNELS;
        let expected = quanta * QUANTUM * RATE as usize / 44_100;
        assert!(frames.abs_diff(expected) <= 1, "{frames} frames for {expected}");
        let mut samples = vec![0.0; tap.available()];
        tap.take(&mut samples);
        assert!(samples[CHANNELS * 10..].iter().all(|s| (*s - 0.5).abs() < 1e-6));
    }
}
