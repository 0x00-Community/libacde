#[cfg(target_os = "macos")]
mod apple;
pub mod bitstream;
#[cfg(target_os = "linux")]
mod gst;
#[cfg(any(target_os = "macos", target_os = "linux"))]
mod pcm;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

pub use bitstream::Codec;

#[derive(Clone, Debug, PartialEq)]
pub enum Config {
    VideoDecoder { codec: String, description: Option<Vec<u8>>, coded: Option<(u32, u32)>, realtime: bool },
    AudioDecoder { codec: String, sample_rate: u32, channels: u32, description: Option<Vec<u8>> },
    VideoEncoder { codec: String, width: u32, height: u32, bitrate: Option<u64>, constant: bool, framerate: Option<f64>, realtime: bool, annexb: bool },
    AudioEncoder { codec: String, sample_rate: u32, channels: u32, bitrate: Option<u64>, adts: bool, frame_duration: Option<u32> },
}

impl Config {
    pub fn codec(&self) -> &str {
        match self {
            Config::VideoDecoder { codec, .. }
            | Config::AudioDecoder { codec, .. }
            | Config::VideoEncoder { codec, .. }
            | Config::AudioEncoder { codec, .. } => codec,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Chunk {
    pub data: Vec<u8>,
    pub timestamp: i64,
    pub duration: Option<i64>,
    pub key: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub timestamp: i64,
    pub duration: Option<i64>,
    pub key: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Sound {
    pub timestamp: i64,
    pub sample_rate: u32,
    pub channels: u32,
    pub frames: u32,
    pub planar: Vec<f32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Encoded {
    pub chunk: Chunk,
    pub description: Option<Vec<u8>>,
    pub coded: Option<(u32, u32)>,
    pub priming: Option<u32>,
}

#[derive(Debug)]
pub enum Input {
    Chunk(Chunk),
    Picture(Picture),
    Sound(Sound),
}

#[derive(Debug, PartialEq)]
pub enum Output {
    Picture(Picture),
    Sound(Sound),
    Encoded(Encoded),
}

impl Output {
    pub fn bytes(&self) -> usize {
        match self {
            Output::Picture(p) => p.rgba.len(),
            Output::Sound(s) => s.planar.len() * 4,
            Output::Encoded(e) => e.chunk.data.len(),
        }
    }
}

pub(crate) trait Session {
    fn push(&mut self, input: Input, out: &mut dyn FnMut(Output) -> bool) -> Result<(), String>;
    fn flush(&mut self, out: &mut dyn FnMut(Output) -> bool) -> Result<(), String>;
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    fn poll(&mut self, _: &mut dyn FnMut(Output) -> bool) -> Result<(), String> {
        Ok(())
    }
}

#[derive(Clone)]
pub(crate) struct Waker {
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    tx: Sender<Command>,
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    scheduled: Arc<AtomicBool>,
}

impl Waker {
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    fn new(tx: &Sender<Command>) -> Self {
        Self { tx: tx.clone(), scheduled: Arc::new(AtomicBool::new(false)) }
    }

    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    fn new(_: &Sender<Command>) -> Self {
        Self {}
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pub(crate) fn wake(&self) {
        if !self.scheduled.swap(true, Ordering::SeqCst) {
            _ = self.tx.send(Command::Poll);
        }
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    fn polled(&self) {
        self.scheduled.store(false, Ordering::SeqCst);
    }
}

pub fn supported(config: &Config) -> bool {
    let Some(codec) = bitstream::codec(config.codec()) else { return false };
    let video = matches!(config, Config::VideoDecoder { .. } | Config::VideoEncoder { .. });
    if codec.is_video() != video {
        return false;
    }
    platform_supported(codec, config)
}

#[cfg(target_os = "macos")]
fn platform_supported(codec: Codec, config: &Config) -> bool {
    apple::supported(codec, config)
}

#[cfg(target_os = "linux")]
fn platform_supported(codec: Codec, config: &Config) -> bool {
    gst::supported(codec, config)
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn platform_supported(_: Codec, _: &Config) -> bool {
    false
}

#[cfg(target_os = "macos")]
fn open(config: &Config, waker: Waker) -> Result<Box<dyn Session>, String> {
    apple::open(config, waker)
}

#[cfg(target_os = "linux")]
fn open(config: &Config, waker: Waker) -> Result<Box<dyn Session>, String> {
    gst::open(config, waker)
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn open(config: &Config, _: Waker) -> Result<Box<dyn Session>, String> {
    Err(format!("{} is not supported on this system", config.codec()))
}

pub trait Sink: Send + 'static {
    fn output(&mut self, output: Output) -> bool;
    fn flushed(&mut self, id: u32, result: Result<(), String>);
    fn failed(&mut self, message: String);
    fn taken(&mut self) {}
}

enum Command {
    Push(Input),
    Flush(u32),
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    Poll,
    Stop,
}

pub struct Instance {
    tx: Option<Sender<Command>>,
    stopping: Arc<AtomicBool>,
}

impl Instance {
    pub fn start(config: Config, sink: impl Sink) -> Result<Self, String> {
        Self::start_with(config, Arc::new(AtomicBool::new(false)), sink)
    }

    pub fn start_with(config: Config, stopping: Arc<AtomicBool>, mut sink: impl Sink) -> Result<Self, String> {
        let (tx, rx) = channel();
        let waker = Waker::new(&tx);
        let stop = stopping.clone();
        std::thread::Builder::new()
            .name("acde-codec".into())
            .spawn(move || run(config, rx, waker, &stop, &mut sink))
            .map_err(|e| format!("codec thread: {e}"))?;
        Ok(Self { tx: Some(tx), stopping })
    }

    pub fn push(&self, input: Input) -> bool {
        self.tx.as_ref().is_some_and(|tx| tx.send(Command::Push(input)).is_ok())
    }

    pub fn flush(&self, id: u32) -> bool {
        self.tx.as_ref().is_some_and(|tx| tx.send(Command::Flush(id)).is_ok())
    }

    pub fn stopping(&self) -> Arc<AtomicBool> {
        self.stopping.clone()
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::SeqCst);
        if let Some(tx) = self.tx.take() {
            _ = tx.send(Command::Stop);
        }
    }
}

fn run(config: Config, rx: Receiver<Command>, waker: Waker, stopping: &AtomicBool, sink: &mut dyn Sink) {
    let mut session = match open(&config, waker.clone()) {
        Ok(session) => session,
        Err(message) => return sink.failed(message),
    };
    let mut gone = false;
    while let Ok(command) = rx.recv() {
        if stopping.load(Ordering::SeqCst) {
            return;
        }
        let mut out = |output: Output| {
            let kept = !stopping.load(Ordering::SeqCst) && sink.output(output);
            gone |= !kept;
            kept
        };
        let result = match command {
            Command::Push(input) => {
                let result = session.push(input, &mut out);
                if !gone {
                    sink.taken();
                }
                result
            }
            Command::Flush(id) => {
                let result = session.flush(&mut out);
                if !gone {
                    sink.flushed(id, result.clone());
                }
                result.map(|_| ())
            }
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            Command::Poll => {
                waker.polled();
                session.poll(&mut out)
            }
            Command::Stop => return,
        };
        if gone || stopping.load(Ordering::SeqCst) {
            return;
        }
        if let Err(message) = result {
            return sink.failed(message);
        }
    }
}
