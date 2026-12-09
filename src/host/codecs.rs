use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use crate::host::binding::{Args, Buffer, Callback, Error, ErrorKind, Value};
use crate::media::codec::{Chunk, Config, Input, Instance, Output, Picture, Sink, Sound};

const NAME: &str = "acde.codecs";
const AHEAD: usize = 2;
const AHEAD_BYTES: usize = 64 << 20;

crate::host::realm::realm_local! {
    static OPEN: RefCell<HashMap<u32, Instance>> = RefCell::new(HashMap::new());
    static NEXT: std::cell::Cell<u32> = const { std::cell::Cell::new(1) };
}

pub fn clear() {
    let open = OPEN.with(|o| std::mem::take(&mut *o.borrow_mut()));
    drop(open);
}

fn config(args: &mut dyn Args, i: usize) -> Result<Config, Error> {
    let bad = |what: &str| Error::new(ErrorKind::Type, format!("{NAME}: {what}"));
    let json = args.json(i).ok_or_else(|| bad("the config is an object"))?;
    let text = |key: &str| json.get(key).and_then(serde_json::Value::as_str).map(str::to_owned);
    let number = |key: &str| json.get(key).and_then(serde_json::Value::as_f64);
    let codec = text("codec").ok_or_else(|| bad("the config has no codec"))?;
    let description =
        json.get("description").and_then(serde_json::Value::as_array).map(|bytes| bytes.iter().filter_map(|b| b.as_u64()).map(|b| b as u8).collect());
    let size = |w: &str, h: &str| Some((number(w)? as u32, number(h)? as u32));
    Ok(match text("kind").as_deref() {
        Some("video-decoder") => Config::VideoDecoder {
            codec,
            description,
            coded: size("codedWidth", "codedHeight"),
            realtime: json.get("optimizeForLatency").and_then(serde_json::Value::as_bool).unwrap_or(false),
        },
        Some("audio-decoder") => Config::AudioDecoder {
            codec,
            sample_rate: number("sampleRate").unwrap_or(0.0) as u32,
            channels: number("numberOfChannels").unwrap_or(0.0) as u32,
            description,
        },
        Some("video-encoder") => Config::VideoEncoder {
            codec,
            width: number("width").unwrap_or(0.0) as u32,
            height: number("height").unwrap_or(0.0) as u32,
            bitrate: number("bitrate").map(|b| b as u64),
            constant: text("bitrateMode").as_deref() == Some("constant"),
            framerate: number("framerate"),
            realtime: text("latencyMode").as_deref() == Some("realtime"),
            annexb: text("avcFormat").as_deref() == Some("annexb") || text("hevcFormat").as_deref() == Some("annexb"),
        },
        Some("audio-encoder") => Config::AudioEncoder {
            codec,
            sample_rate: number("sampleRate").unwrap_or(0.0) as u32,
            channels: number("numberOfChannels").unwrap_or(0.0) as u32,
            bitrate: number("bitrate").map(|b| b as u64),
            adts: text("aacFormat").as_deref() == Some("adts"),
            frame_duration: number("opusFrameDuration").map(|d| d as u32),
        },
        _ => return Err(bad("the config's kind is video-decoder, audio-decoder, video-encoder or audio-encoder")),
    })
}

struct PageSink {
    on_event: Callback,
    stopping: Arc<AtomicBool>,
    taken: Receiver<usize>,
    give: Sender<usize>,
    ahead: usize,
    ahead_bytes: usize,
}

impl PageSink {
    fn wait_for_room(&mut self, bytes: usize) -> bool {
        loop {
            while let Ok(done) = self.taken.try_recv() {
                self.ahead -= 1;
                self.ahead_bytes -= done;
            }
            if self.ahead < AHEAD && (self.ahead == 0 || self.ahead_bytes + bytes <= AHEAD_BYTES) {
                return true;
            }
            if self.stopping.load(Ordering::SeqCst) || !self.on_event.alive() {
                return false;
            }
            if let Ok(done) = self.taken.recv_timeout(Duration::from_millis(20)) {
                self.ahead -= 1;
                self.ahead_bytes -= done;
            }
        }
    }
}

fn picture(p: Picture) -> Value {
    Value::Object(vec![
        ("type", "picture".into()),
        ("width", p.width.into()),
        ("height", p.height.into()),
        ("timestamp", (p.timestamp as f64).into()),
        ("duration", p.duration.map(|d| d as f64).into()),
        ("data", Value::Buffer(Buffer::bytes(p.rgba))),
    ])
}

fn sound(s: Sound) -> Value {
    Value::Object(vec![
        ("type", "sound".into()),
        ("timestamp", (s.timestamp as f64).into()),
        ("sampleRate", s.sample_rate.into()),
        ("channels", s.channels.into()),
        ("frames", s.frames.into()),
        ("data", Value::Buffer(Buffer::elements(s.planar))),
    ])
}

impl Sink for PageSink {
    fn output(&mut self, output: Output) -> bool {
        let bytes = output.bytes();
        if !self.wait_for_room(bytes) {
            return false;
        }
        let value = match output {
            Output::Picture(p) => picture(p),
            Output::Sound(s) => sound(s),
            Output::Encoded(e) => Value::Object(vec![
                ("type", "chunk".into()),
                ("timestamp", (e.chunk.timestamp as f64).into()),
                ("duration", e.chunk.duration.map(|d| d as f64).into()),
                ("key", e.chunk.key.into()),
                ("data", Value::Buffer(Buffer::bytes(e.chunk.data))),
                ("description", e.description.map(|d| Value::Buffer(Buffer::bytes(d))).unwrap_or(Value::Undefined)),
                ("codedWidth", e.coded.map(|(w, _)| w).into()),
                ("codedHeight", e.coded.map(|(_, h)| h).into()),
                ("priming", e.priming.map_or(Value::Undefined, Value::from)),
            ]),
        };
        self.ahead += 1;
        self.ahead_bytes += bytes;
        let give = self.give.clone();
        self.on_event.call_then(vec![value], move || _ = give.send(bytes))
    }

    fn flushed(&mut self, id: u32, result: Result<(), String>) {
        let error = result.err().map_or(Value::Undefined, Value::from);
        self.on_event.call(vec![Value::Object(vec![("type", "flushed".into()), ("id", id.into()), ("error", error)])]);
    }

    fn taken(&mut self) {
        self.on_event.call(vec![Value::Object(vec![("type", "taken".into())])]);
    }

    fn failed(&mut self, message: String) {
        self.on_event.call(vec![Value::Object(vec![("type", "error".into()), ("message", message.into())])]);
    }
}

fn with_open<R>(id: u32, f: impl FnOnce(&Instance) -> R) -> Option<R> {
    OPEN.with(|o| o.borrow().get(&id).map(f))
}

fn chunk(args: &mut dyn Args, at: usize) -> Result<Chunk, Error> {
    let data = args.bytes(at).ok_or_else(|| Error::new(ErrorKind::Type, format!("{NAME}: the chunk's data is a BufferSource")))?;
    let duration = if args.given(at + 2) && !args.is_undefined(at + 2) { Some(args.f64(at + 2) as i64) } else { None };
    Ok(Chunk { data, timestamp: args.f64(at + 1) as i64, duration, key: args.bool(at + 3) })
}

crate::host::binding::natives! { pub(crate) CODECS:
    "supported" => fn supported(args) {
        let config = config(args, 0)?;
        Ok(crate::media::codec::supported(&config).into())
    }
    "open" => fn open(args) {
        let config = config(args, 0)?;
        let Some(on_event) = args.callback(1) else {
            return Err(Error::new(ErrorKind::Type, format!("{NAME}: onEvent is not a function")));
        };
        let (give, taken) = channel();
        let stopping = Arc::new(AtomicBool::new(false));
        let sink = PageSink { on_event, stopping: stopping.clone(), taken, give, ahead: 0, ahead_bytes: 0 };
        let instance = Instance::start_with(config, stopping, sink).map_err(|m| Error::new(ErrorKind::Error, format!("{NAME}: {m}")))?;
        let id = NEXT.with(|n| {
            let id = n.get();
            n.set(id.wrapping_add(1).max(1));
            id
        });
        OPEN.with(|o| o.borrow_mut().insert(id, instance));
        Ok(id.into())
    }
    "decode" => fn decode(args) {
        let id = args.u32(0);
        let chunk = chunk(args, 1)?;
        Ok(with_open(id, |codec| codec.push(Input::Chunk(chunk))).unwrap_or(false).into())
    }
    "encodeVideo" => fn encode_video(args) {
        let id = args.u32(0);
        let Some(rgba) = args.bytes(1) else {
            return Err(Error::new(ErrorKind::Type, format!("{NAME}: the frame's pixels are a BufferSource")));
        };
        let (width, height) = (args.u32(2), args.u32(3));
        if crate::host::binding::rgba_len(width, height) != Some(rgba.len()) {
            return Err(Error::new(ErrorKind::Range, format!("{NAME}: {width}x{height} RGBA is not {} bytes", rgba.len())));
        }
        let duration = if args.given(5) && !args.is_undefined(5) { Some(args.f64(5) as i64) } else { None };
        let picture = Picture { width, height, rgba, timestamp: args.f64(4) as i64, duration, key: args.bool(6) };
        Ok(with_open(id, |codec| codec.push(Input::Picture(picture))).unwrap_or(false).into())
    }
    "encodeAudio" => fn encode_audio(args) {
        let id = args.u32(0);
        let planar = args.read_elements::<f32, _>(1, <[f32]>::to_vec).ok_or_else(|| Error::new(ErrorKind::Type, format!("{NAME}: the samples are a Float32Array")))?;
        let sound = Sound { timestamp: args.f64(2) as i64, sample_rate: args.u32(3), channels: args.u32(4), frames: args.u32(5), planar };
        Ok(with_open(id, |codec| codec.push(Input::Sound(sound))).unwrap_or(false).into())
    }
    "flush" => fn flush(args) {
        let (id, flush) = (args.u32(0), args.u32(1));
        Ok(with_open(id, |codec| codec.flush(flush)).unwrap_or(false).into())
    }
    "close" => fn close(args) {
        let id = args.u32(0);
        let instance = OPEN.with(|o| o.borrow_mut().remove(&id));
        drop(instance);
        Ok(Value::Undefined)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_video_frame_whose_size_overflows_is_refused() {
        crate::host::j8web::test_page(
            &[("codecs", super::CODECS)],
            || {},
            |eval| {
                let encoded = "(() => { try { codecs.encodeVideo(1, new Uint8Array(0), 2 ** 31, 2 ** 31, 0); return 'taken' } catch (e) { return e.name } })()";
                assert_eq!(eval(encoded), "RangeError");
            },
        );
    }
}
