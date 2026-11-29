use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::level::Level;
use super::mic;

pub(super) const FRAME: usize = (mic::RATE as usize / 100) * 2;
pub(super) const LIMIT: Duration = Duration::from_secs(60);
pub(super) const ANSWER: Duration = Duration::from_secs(10);
const GAP: Duration = Duration::from_secs(1);

#[derive(Default)]
pub(super) struct Heard {
    pub(super) bytes: usize,
    pub(super) last: Option<Instant>,
    pub(super) pending: Vec<u8>,
    level: Level,
}

impl Heard {
    pub(super) fn take(&mut self, id: u32, chunk: &[u8], emit: &impl Fn(Value)) {
        let now = Instant::now();
        if let Some(gap) = self.last.map(|last| now - last)
            && gap > GAP
        {
            log::warn!("voice #{id}: no audio from the microphone for {:.1} s", gap.as_secs_f64());
        }
        self.last = Some(now);
        self.bytes += chunk.len();
        self.level.feed(chunk, |value| emit(json!({"type": "level", "value": value})));
        self.pending.extend_from_slice(chunk);
    }

    pub(super) fn seconds(&self) -> f64 {
        self.bytes as f64 / f64::from(mic::RATE * 2)
    }
}
