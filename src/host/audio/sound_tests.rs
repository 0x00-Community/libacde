use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

use super::*;
use crate::media::{Ranged, Source, wav};

struct Gated {
    bytes: Vec<u8>,
    open_to: Mutex<u64>,
    moved: Condvar,
    closed: AtomicBool,
    interrupts: AtomicU64,
}

impl Gated {
    fn new(bytes: Vec<u8>, open_to: u64) -> Arc<Gated> {
        Arc::new(Gated { bytes, open_to: Mutex::new(open_to), moved: Condvar::new(), closed: AtomicBool::new(false), interrupts: AtomicU64::new(0) })
    }

    fn open_to(&self, at: u64) {
        *self.open_to.lock().expect("the gate") = at;
        self.moved.notify_all();
    }
}

impl Ranged for Gated {
    fn size(&self) -> u64 {
        self.bytes.len() as u64
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<usize> {
        let seen = self.interrupts.load(Ordering::Acquire);
        let mut open_to = self.open_to.lock().expect("the gate");
        while offset >= *open_to && offset < self.size() && !self.closed.load(Ordering::Acquire) {
            if self.interrupts.load(Ordering::Acquire) != seen {
                return Err(std::io::Error::other("gave way to a seek"));
            }
            open_to = self.moved.wait(open_to).expect("the gate");
        }
        if self.closed.load(Ordering::Acquire) {
            return Err(std::io::Error::new(std::io::ErrorKind::ConnectionAborted, "closed"));
        }
        let end = (*open_to).min(self.size());
        let n = buf.len().min(end.saturating_sub(offset) as usize);
        buf[..n].copy_from_slice(&self.bytes[offset as usize..offset as usize + n]);
        Ok(n)
    }

    fn interrupt(&self) {
        self.interrupts.fetch_add(1, Ordering::AcqRel);
        let _gate = self.open_to.lock().expect("the gate");
        self.moved.notify_all();
    }

    fn close(&self) {
        self.closed.store(true, Ordering::Release);
        let _gate = self.open_to.lock().expect("the gate");
        self.moved.notify_all();
    }
}

const SECOND: u64 = 48_000 * 2 * 2;

fn quantum(sound: &mut VideoSound, slowest: &mut Duration) -> (bool, f32) {
    let mut out = [[0.0; QUANTUM]; 2];
    let started = Instant::now();
    let ended = sound.render(&mut out, RATE, 1.0, 1.0, false);
    *slowest = (*slowest).max(started.elapsed());
    (ended, out[0].iter().fold(0.0f32, |m, v| m.max(v.abs())))
}

fn until_loud(sound: &mut VideoSound, slowest: &mut Duration) -> bool {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if quantum(sound, slowest).1 > 0.1 {
            return true;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    false
}

#[test]
fn a_stalled_network_gives_silence_and_never_blocks_the_mixer() {
    let gated = Gated::new(wav(48_000, 2, 440.0, 3.0), SECOND);
    let (player, _) = crate::media::Player::sound(Source::Ranged(gated.clone())).expect("the header arrived");
    assert!(player.first_audio(Duration::from_secs(5)));
    let mut sound = VideoSound::new(Arc::new(player));
    let mut slowest = Duration::ZERO;
    let mut loud = 0;
    for _ in 0..(2 * 48_000 / QUANTUM) {
        let (ended, peak) = quantum(&mut sound, &mut slowest);
        assert!(!ended, "a stall is no end");
        if peak > 0.1 {
            loud += 1;
        }
        std::thread::sleep(Duration::from_micros(200));
    }
    let heard = loud as f64 * QUANTUM as f64 / 48_000.0;
    assert!((0.9..=1.05).contains(&heard), "it plays what arrived, about 1 s, then is silent: {heard} s");
    let stalled = sound.time();
    assert!((0.9..=1.05).contains(&stalled), "the clock waits with the sound: {stalled}");
    for _ in 0..50 {
        assert_eq!(quantum(&mut sound, &mut slowest).1, 0.0);
    }
    assert_eq!(sound.time(), stalled);

    let started = Instant::now();
    sound.seek(0.25);
    assert!(until_loud(&mut sound, &mut slowest), "a seek into what arrived plays again");
    assert!((sound.time() - 0.25).abs() < 0.1, "{}", sound.time());
    sound.seek(2.0);
    for _ in 0..50 {
        assert_eq!(quantum(&mut sound, &mut slowest).1, 0.0, "a seek past what arrived is silent");
    }
    gated.open_to(u64::MAX);
    assert!(until_loud(&mut sound, &mut slowest), "and plays once the bytes come");
    assert!(sound.time() >= 2.0, "{}", sound.time());
    assert!(started.elapsed() < Duration::from_secs(5));

    gated.open_to(SECOND / 2);
    sound.seek(2.5);
    let dropped = Instant::now();
    drop(sound);
    let dropping = dropped.elapsed();
    let deadline = Instant::now() + Duration::from_secs(2);
    while !gated.closed.load(Ordering::Acquire) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(gated.closed.load(Ordering::Acquire), "dropping the sound closes its source");
    assert!(slowest < Duration::from_millis(20), "the slowest quantum took {slowest:?}");
    assert!(dropping < Duration::from_millis(20), "dropping took {dropping:?}");
}

#[test]
fn a_sound_alone_ends_when_its_audio_runs_out() {
    let bytes: Arc<[u8]> = wav(48_000, 1, 440.0, 0.2).into();
    let (player, _) = crate::media::Player::sound(bytes).expect("a wav");
    assert!(player.first_audio(Duration::from_secs(5)));
    let mut sound = VideoSound::new(Arc::new(player));
    let mut slowest = Duration::ZERO;
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut ended = false;
    while !ended && Instant::now() < deadline {
        ended = quantum(&mut sound, &mut slowest).0;
    }
    assert!(ended);
    assert!((sound.time() - 0.2).abs() < 0.01, "{}", sound.time());
}
