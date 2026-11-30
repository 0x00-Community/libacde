use std::time::{Duration, Instant};

use acde_wire::asr::SAMPLE_RATE;

pub(super) const FRAME: usize = (SAMPLE_RATE as usize / 100) * 2;
pub(super) const LIMIT: Duration = Duration::from_secs(60);
pub(super) const ANSWER: Duration = Duration::from_secs(10);
const GAP: Duration = Duration::from_secs(1);

#[derive(Default)]
pub(super) struct Heard {
    pub(super) bytes: usize,
    pub(super) last: Option<Instant>,
    pub(super) pending: Vec<u8>,
}

impl Heard {
    pub(super) fn take(&mut self, id: u32, samples: &[i16]) {
        let now = Instant::now();
        if let Some(gap) = self.last.map(|last| now - last)
            && gap > GAP
        {
            log::warn!("voice #{id}: no audio from the speech service for {:.1} s", gap.as_secs_f64());
        }
        self.last = Some(now);
        self.bytes += samples.len() * 2;
        self.pending.extend(samples.iter().flat_map(|sample| sample.to_le_bytes()));
    }

    pub(super) fn summary(&self) -> String {
        match self.bytes {
            0 => String::new(),
            bytes => format!(", received {:.1} s of audio", bytes as f64 / f64::from(SAMPLE_RATE * 2)),
        }
    }
}
