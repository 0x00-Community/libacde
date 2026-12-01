use std::collections::{BTreeMap, HashMap};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;

use super::bitstream::{self, Codec};
use super::{Config, Session, Waker};

mod audio;
mod video;
mod yuv;

const BIAS_MICROS: i64 = 3_600_000_000;
const LATEST_NANOS: i128 = (u64::MAX / 4) as i128;
const STALL: Duration = Duration::from_secs(30);
const WAIT: gst::ClockTime = gst::ClockTime::from_mseconds(50);
const AHEAD: u32 = 2;
const UNFIT_DECODERS: [&str; 2] = ["openh264dec", "faad"];

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

pub(super) fn supported(codec: Codec, config: &Config) -> bool {
    if crate::media::gst::init().is_err() {
        return false;
    }
    match config {
        Config::VideoDecoder { .. } => video::decodes(codec, config),
        Config::VideoEncoder { .. } => video::encodes(codec, config),
        Config::AudioDecoder { .. } => audio::decodes(codec, config),
        Config::AudioEncoder { .. } => audio::encodes(codec, config),
    }
}

pub(super) fn open(config: &Config, waker: Waker) -> Result<Box<dyn Session>, String> {
    crate::media::gst::init()?;
    let unsupported = || format!("{} is not supported by this system's GStreamer plugins", config.codec());
    let codec = bitstream::codec(config.codec()).ok_or_else(|| format!("{} is not a codec this system knows", config.codec()))?;
    if !super::supported(config) {
        return Err(unsupported());
    }
    match config {
        Config::VideoDecoder { .. } => video::decoder(codec, config, waker),
        Config::VideoEncoder { .. } => video::encoder(codec, config, waker),
        Config::AudioDecoder { .. } => audio::decoder(codec, config, waker),
        Config::AudioEncoder { .. } => audio::encoder(codec, config, waker),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    Decoder,
    ParsedDecoder,
    Encoder,
}

fn usable(factory: &gst::ElementFactory) -> bool {
    static SEEN: OnceLock<Mutex<HashMap<String, bool>>> = OnceLock::new();
    let seen = SEEN.get_or_init(Mutex::default);
    let name = factory.name().to_string();
    if let Some(&ok) = lock(seen).get(&name) {
        return ok;
    }
    let ok = factory.create().build().is_ok_and(|element| {
        let ready = element.set_state(gst::State::Ready).is_ok();
        _ = element.set_state(gst::State::Null);
        ready
    });
    lock(seen).insert(name, ok);
    ok
}

fn pick(role: Role, video: bool, caps: &gst::Caps, wanted: &[&str]) -> Option<gst::ElementFactory> {
    let media = if video { gst::ElementFactoryType::MEDIA_VIDEO } else { gst::ElementFactoryType::MEDIA_AUDIO };
    let kind = match role {
        Role::Decoder | Role::ParsedDecoder => gst::ElementFactoryType::DECODER,
        Role::Encoder => gst::ElementFactoryType::ENCODER,
    };
    let lowest = if wanted.is_empty() { gst::Rank::MARGINAL } else { gst::Rank::NONE };
    let mut factories: Vec<gst::ElementFactory> = gst::ElementFactory::factories_with_type(kind | media, lowest)
        .into_iter()
        .filter(|f| wanted.is_empty() || wanted.contains(&f.name().as_str()))
        .filter(|f| role == Role::Encoder || !UNFIT_DECODERS.contains(&f.name().as_str()))
        .filter(|f| match role {
            Role::Decoder => f.can_sink_all_caps(caps),
            Role::ParsedDecoder => f.can_sink_any_caps(caps),
            Role::Encoder => f.can_src_any_caps(caps),
        })
        .collect();
    factories.sort_by_key(|f| (wanted.iter().position(|w| *w == f.name().as_str()), std::cmp::Reverse(f.rank())));
    factories.into_iter().find(usable)
}

fn make(factory: &gst::ElementFactory) -> Result<gst::Element, String> {
    factory.create().build().map_err(|_| format!("the GStreamer element {} cannot be made", factory.name()))
}

fn strict(element: &gst::Element) {
    if element.find_property("max-errors").is_some() {
        element.set_property("max-errors", 0i32);
    }
}

pub(super) struct Pipe {
    pipeline: gst::Pipeline,
    src: gst_app::AppSrc,
    sink: gst_app::AppSink,
    name: String,
}

impl Pipe {
    fn new(name: &str, input: &gst::Caps, middle: &[gst::Element], output: &gst::Caps, waker: Waker) -> Result<Self, String> {
        let pipeline = gst::Pipeline::new();
        let src = gst_app::AppSrc::builder().caps(input).format(gst::Format::Time).is_live(false).block(false).max_bytes(0).build();
        let ended = waker.clone();
        let callbacks = gst_app::AppSinkCallbacks::builder()
            .new_sample(move |_| {
                waker.wake();
                Ok(gst::FlowSuccess::Ok)
            })
            .eos(move |_| ended.wake())
            .build();
        let sink = gst_app::AppSink::builder().caps(output).sync(false).max_buffers(AHEAD).drop(false).callbacks(callbacks).build();
        let mut all: Vec<&gst::Element> = vec![src.upcast_ref()];
        all.extend(middle);
        all.push(sink.upcast_ref());
        pipeline.add_many(all.iter().copied()).map_err(|e| format!("{name}: {e}"))?;
        gst::Element::link_many(all.iter().copied()).map_err(|e| format!("{name}: the GStreamer elements do not fit together ({e})"))?;
        let pipe = Self { pipeline, src, sink, name: name.to_owned() };
        pipe.play()?;
        Ok(pipe)
    }

    fn play(&self) -> Result<(), String> {
        self.pipeline.set_state(gst::State::Playing).map(|_| ()).map_err(|_| self.error().unwrap_or_else(|| format!("{}: GStreamer cannot start", self.name)))
    }

    fn error(&self) -> Option<String> {
        let bus = self.pipeline.bus()?;
        while let Some(message) = bus.pop_filtered(&[gst::MessageType::Error]) {
            if let gst::MessageView::Error(e) = message.view() {
                return Some(format!("{}: {}", self.name, e.error()));
            }
        }
        None
    }

    fn push(&self, buffer: gst::Buffer) -> Result<(), String> {
        if let Some(error) = self.error() {
            return Err(error);
        }
        self.src.push_buffer(buffer).map(|_| ()).map_err(|e| self.error().unwrap_or_else(|| format!("{}: GStreamer refused a buffer ({e:?})", self.name)))
    }

    fn set_caps(&self, caps: &gst::Caps) {
        self.src.set_caps(Some(caps));
    }

    fn send(&self, event: gst::Event) {
        self.src.send_event(event);
    }

    fn pull(&self) -> Result<Option<gst::Sample>, String> {
        if let Some(error) = self.error() {
            return Err(error);
        }
        Ok(self.sink.try_pull_sample(gst::ClockTime::ZERO))
    }

    fn finish(&self, each: &mut dyn FnMut(gst::Sample) -> Result<bool, String>) -> Result<(), String> {
        self.src.end_of_stream().map_err(|e| format!("{}: GStreamer cannot end the stream ({e:?})", self.name))?;
        let mut moved = Instant::now();
        loop {
            if let Some(error) = self.error() {
                return Err(error);
            }
            match self.sink.try_pull_sample(WAIT) {
                Some(sample) => {
                    moved = Instant::now();
                    if !each(sample)? {
                        break;
                    }
                }
                None if self.sink.is_eos() => break,
                None if moved.elapsed() > STALL => return Err(format!("{}: GStreamer did not finish", self.name)),
                None => {}
            }
        }
        self.restart()
    }

    fn restart(&self) -> Result<(), String> {
        if self.src.send_event(gst::event::FlushStart::new()) && self.src.send_event(gst::event::FlushStop::new(true)) {
            return Ok(());
        }
        Err(self.error().unwrap_or_else(|| format!("{}: GStreamer cannot start over after a flush", self.name)))
    }
}

impl Drop for Pipe {
    fn drop(&mut self) {
        _ = self.pipeline.set_state(gst::State::Null);
    }
}

#[derive(Default)]
pub(super) struct Times {
    origin: Option<i64>,
    known: BTreeMap<u64, (i64, Option<i64>)>,
    shift: Option<i128>,
}

impl Times {
    fn nanos(timestamp: i64, origin: i64) -> u64 {
        ((i128::from(timestamp) - i128::from(origin)) * 1000).clamp(0, LATEST_NANOS) as u64
    }

    fn mark(&mut self, buffer: &mut gst::BufferRef, timestamp: i64, duration: Option<i64>) -> u64 {
        let origin = *self.origin.get_or_insert(timestamp.saturating_sub(BIAS_MICROS));
        let pts = Self::nanos(timestamp, origin);
        buffer.set_pts(gst::ClockTime::from_nseconds(pts));
        if let Some(duration) = duration {
            buffer.set_duration(gst::ClockTime::from_useconds(duration.max(0) as u64));
        }
        pts
    }

    fn stamp(&mut self, buffer: &mut gst::BufferRef, timestamp: i64, duration: Option<i64>) {
        let pts = self.mark(buffer, timestamp, duration);
        self.known.insert(pts, (timestamp, duration));
    }

    fn take(&mut self, pts: Option<gst::ClockTime>) -> Option<(i64, Option<i64>)> {
        let given = i128::from(pts?.nseconds());
        if self.shift.is_none() && !self.known.contains_key(&(given as u64)) {
            self.shift = self.known.keys().next().map(|&first| given - i128::from(first));
        }
        let pts = (given - self.shift.unwrap_or(0)).clamp(0, LATEST_NANOS) as u64;
        if let Some(known) = self.known.remove(&pts) {
            self.known = self.known.split_off(&pts);
            return Some(known);
        }
        let origin = self.origin?;
        Some((origin.saturating_add((pts / 1000) as i64), None))
    }

    fn clear(&mut self) {
        self.origin = None;
        self.known.clear();
        self.shift = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamps_go_through_gstreamer_and_come_back_exactly() {
        gst::init().expect("GStreamer");
        let mut times = Times::default();
        let mut stamped = Vec::new();
        for (timestamp, duration) in [(-7_000, Some(13_500)), (13_000, Some(20_000)), (33_000, None), (i64::MIN, None)] {
            let mut buffer = gst::Buffer::new();
            times.stamp(buffer.get_mut().expect("a new buffer"), timestamp, duration);
            stamped.push(buffer.pts());
        }
        assert_eq!(times.take(stamped[0]), Some((-7_000, Some(13_500))));
        assert_eq!(times.take(stamped[2]), Some((33_000, None)));
        assert_eq!(times.take(stamped[1]), Some((13_000, None)));
        assert_eq!(stamped[3], Some(gst::ClockTime::ZERO));
        times.clear();
        assert_eq!(times.take(stamped[0]), None);
    }

    #[test]
    fn an_encoder_that_moves_every_timestamp_by_the_same_amount_still_maps_back() {
        gst::init().expect("GStreamer");
        let mut times = Times::default();
        let later = gst::ClockTime::from_seconds(3_600_000);
        let mut stamped = Vec::new();
        for timestamp in [0, 33_333, 66_666] {
            let mut buffer = gst::Buffer::new();
            times.stamp(buffer.get_mut().expect("a new buffer"), timestamp, Some(33_333));
            stamped.push(buffer.pts().map(|pts| pts + later));
        }
        let back: Vec<_> = stamped.iter().map(|&pts| times.take(pts)).collect();
        assert_eq!(back, [Some((0, Some(33_333))), Some((33_333, Some(33_333))), Some((66_666, Some(33_333)))]);
    }
}
