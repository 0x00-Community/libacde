mod analyser;
mod biquad;
mod budget;
mod compressor;
mod convolver;
mod decode;
mod delay;
mod graph;
mod live;
mod mixer;
mod output;
#[cfg(not(target_os = "linux"))]
mod output_cpal;
mod shaper;
mod spatial;
pub mod video;
mod wave;

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Duration;

use crate::host::bind::{self, arg_bool, arg_u32};
use crate::host::binding::{Args, Callback, Error, ErrorKind, Value};
use crate::host::{offload, rt};
use budget::{Budget, MAX_SAMPLES, Ticket};
use convolver::Convolver;
use delay::Delay;
use graph::{AudioData, Graph, Kind, NodeOp, ParamOp, QUANTUM, Shared};
use mixer::{Clock, Cmd, MediaOp, Mixer, Note, RATE};
use output::Ctl;
use realfft::num_complex::Complex64;
use video::{Picture, VideoSound};
use wave::{PeriodicWave, Wave};

enum Feed {
    File { player: Arc<crate::media::Player>, epoch: u64 },
    Live { capture: Arc<crate::media::capture::Capture>, seq: u64, black: bool },
}

struct Video {
    feed: Feed,
    picture: Picture,
}

#[derive(Default)]
struct State {
    web: u64,
    notify: Notify,
    clocks: HashMap<u32, Arc<Clock>>,
    nodes: HashMap<u32, Arc<Shared>>,
    buffers: HashMap<u32, Arc<AudioData>>,
    media: HashMap<u32, Arc<AtomicU64>>,
    videos: HashMap<u32, Video>,
    offline: Mixer,
    offline_contexts: HashMap<u32, Offline>,
    offline_nodes: HashMap<u32, u32>,
    budget: Arc<Budget>,
    spectra: HashMap<u32, analyser::Spectrum>,
    basic: HashMap<(Wave, u64), Weak<PeriodicWave>>,
    waves: HashMap<u32, Arc<PeriodicWave>>,
}

struct Offline {
    channels: usize,
    length: usize,
}

const RENDERERS: usize = 4;

fn renderers() -> &'static offload::Pool {
    static POOL: OnceLock<offload::Pool> = OnceLock::new();
    POOL.get_or_init(|| offload::Pool::new("acde-offline-audio", RENDERERS))
}

fn offline_cmd(s: &mut State, cmd: Cmd) -> Option<Cmd> {
    let offline = match &cmd {
        Cmd::CreateNode { ctx, node, .. } if s.offline_contexts.contains_key(ctx) => {
            s.offline_nodes.insert(*node, *ctx);
            true
        }
        Cmd::Connect { from, .. } | Cmd::Disconnect { from, .. } => s.offline_nodes.contains_key(from),
        Cmd::Node { node, .. } => s.offline_nodes.contains_key(node),
        Cmd::Running { ctx, .. } | Cmd::CloseContext { ctx } => s.offline_contexts.contains_key(ctx),
        _ => false,
    };
    if !offline {
        return Some(cmd);
    }
    s.offline.apply(cmd);
    None
}

fn render_offline(mut graph: Graph, offline: Offline, clock: Arc<Clock>, cancelled: &AtomicBool) -> Result<(AudioData, Vec<u32>), String> {
    let mut channels: Vec<Vec<f32>> = Vec::new();
    for _ in 0..offline.channels {
        let mut channel = Vec::new();
        channel.try_reserve_exact(offline.length).map_err(|_| format!("not enough memory for {} frames of {} channels", offline.length, offline.channels))?;
        channels.push(channel);
    }
    let mut ended = Vec::new();
    let mut done = 0;
    while done < offline.length {
        if cancelled.load(Ordering::Relaxed) {
            return Err("the page that started the rendering is gone".into());
        }
        let mut bus = [[0.0; QUANTUM]; 2];
        graph.render(&mut bus, &mut ended);
        let n = (offline.length - done).min(QUANTUM);
        match &mut channels[..] {
            [mono] => mono.extend((0..n).map(|i| (bus[0][i] + bus[1][i]) * 0.5)),
            [left, right] => {
                left.extend_from_slice(&bus[0][..n]);
                right.extend_from_slice(&bus[1][..n]);
            }
            _ => {}
        }
        done += n;
        clock.frames.store(graph.frame, Ordering::Release);
    }
    Ok((AudioData { rate: graph.rate(), channels }, ended))
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

fn web() -> Option<u64> {
    let web = with_state(|s| s.web);
    if web != 0 {
        return Some(web);
    }
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let web = NEXT.fetch_add(1, Ordering::Relaxed);
    let name = rt::web_name();
    let notify = with_state(|s| s.notify.clone());
    if !output::send(Ctl::Open { web, name, notify }) {
        return None;
    }
    with_state(|s| s.web = web);
    Some(web)
}

fn send(cmd: Cmd) {
    let Some(cmd) = with_state(|s| offline_cmd(s, cmd)) else { return };
    let web = with_state(|s| s.web);
    if web != 0 {
        output::send(Ctl::Cmd(web, cmd));
    }
}

pub fn install(scope: &mut v8::PinScope, natives: v8::Local<v8::Object>) {
    let audio = v8::Object::new(scope);
    let rate = v8::Number::new(scope, RATE);
    bind::set(scope, audio, "sampleRate", rate.into());
    let types = v8::Array::new(scope, crate::media::TYPES.len() as i32);
    for (i, kind) in crate::media::TYPES.iter().enumerate() {
        let kind = bind::string(scope, kind);
        types.set_index(scope, i as u32, kind.into());
    }
    bind::set(scope, audio, "videoTypes", types.into());
    crate::host::binding::v8::install(scope, audio, AUDIO);
    crate::methods!(scope, audio,
        "setCurve" => set_curve,
        "createPeriodicWave" => create_periodic_wave,
        "automateCurve" => automate_curve,
        "biquadResponse" => biquad_response,
        "analyse" => analyse,
        "startRendering" => start_rendering,
        "decode" => decode,
        "createBuffer" => create_buffer,
        "channelData" => channel_data,
        "openMedia" => open_media,
        "openVideo" => open_video,
    );
    bind::set(scope, natives, "audio", audio.into());
}

pub fn clear() {
    let state = with_state(std::mem::take);
    state.budget.cancelled.store(true, Ordering::Relaxed);
    if state.web != 0 {
        output::send(Ctl::Close(state.web));
    }
    drop(state);
}

#[derive(Clone, Default)]
pub struct Notify(Arc<Mutex<Option<Callback>>>);

impl Notify {
    pub fn send(&self, notes: Vec<Note>) {
        let Some(callback) = self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone() else { return };
        for note in notes {
            let (kind, id) = match note {
                Note::Ended(id) => (0, id),
                Note::MediaEnded(id) => (1, id),
            };
            callback.call(vec![Value::from(kind), Value::from(id)]);
        }
    }

    fn set(&self, callback: Callback) {
        *self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(callback);
    }
}

fn int(args: &mut dyn Args, i: usize) -> i32 {
    let n = args.f64(i);
    if n.is_finite() { n as i32 } else { -1 }
}

fn finite(args: &mut dyn Args, i: usize) -> f64 {
    let n = args.f64(i);
    if n.is_finite() { n } else { 0.0 }
}

fn sent(cmd: Cmd) -> Result<Value, Error> {
    send(cmd);
    Ok(Value::Undefined)
}

fn no_output() -> Error {
    Error::new(ErrorKind::Error, "NotSupportedError: no audio output")
}

crate::host::binding::natives! { pub(crate) AUDIO:
    "onEvent" => fn on_event(args) {
        let Some(callback) = args.callback(0) else { return Err(Error::new(ErrorKind::Type, "audio.onEvent: not a function")) };
        with_state(|s| s.notify.set(callback));
        Ok(Value::Undefined)
    }
    "createContext" => fn create_context(args) {
        let (ctx, dest) = (args.u32(0), args.u32(1));
        if web().is_none() {
            return Err(no_output());
        }
        let clock = Arc::new(Clock::new());
        with_state(|s| s.clocks.insert(ctx, clock.clone()));
        sent(Cmd::CreateContext { ctx, dest, clock, rate: RATE })
    }
    "createOfflineContext" => fn create_offline_context(args) {
        let (ctx, dest) = (args.u32(0), args.u32(1));
        let channels = args.u32(2) as usize;
        let length = args.f64(3);
        let rate = args.f64(4);
        if !(1..=2).contains(&channels) || !(length >= 1.0 && length * channels as f64 <= MAX_SAMPLES as f64) || !(3000.0..=768_000.0).contains(&rate) {
            return Err(Error::new(ErrorKind::Type, "audio.createOfflineContext: bad channels, length or sample rate"));
        }
        let clock = Arc::new(Clock::offline(rate));
        with_state(|s| {
            s.clocks.insert(ctx, clock.clone());
            s.offline_contexts.insert(ctx, Offline { channels, length: length as usize });
            s.offline_nodes.insert(dest, ctx);
            s.offline.apply(Cmd::CreateContext { ctx, dest, clock, rate });
        });
        Ok(Value::Undefined)
    }
    "setFilterType" => fn set_filter_type(args) {
        sent(Cmd::Node { node: args.u32(0), op: NodeOp::Filter(biquad::FilterType::from_code(args.u32(1))) })
    }
    "setDelayMax" => fn set_delay_max(args) {
        let (node, seconds, rate) = (args.u32(0), finite(args, 1), finite(args, 2));
        let budget = with_state(|s| s.budget.clone());
        let delay = (seconds <= 180.0).then(|| Delay::new(seconds, rate, &budget)).flatten();
        let made = delay.is_some();
        if let Some(delay) = delay {
            send(Cmd::Node { node, op: NodeOp::Delay(Box::new(delay)) });
        }
        Ok(made.into())
    }
    "setOversample" => fn set_oversample(args) {
        sent(Cmd::Node { node: args.u32(0), op: NodeOp::Oversample(shaper::Oversample::from_code(args.u32(1))) })
    }
    "setImpulse" => fn set_impulse(args) {
        let (node, buffer, normalize) = (args.u32(0), args.u32(1), args.bool(2));
        let Some(response) = with_state(|s| s.buffers.get(&buffer).cloned()) else {
            send(Cmd::Node { node, op: NodeOp::Impulse(None) });
            return Ok(true.into());
        };
        let budget = with_state(|s| s.budget.clone());
        let convolver = Convolver::new(&response, normalize, &budget);
        let fits = convolver.is_some() || response.len() == 0;
        if fits {
            send(Cmd::Node { node, op: NodeOp::Impulse(convolver.map(Box::new)) });
        }
        Ok(fits.into())
    }
    "reduction" => fn reduction(args) {
        let node = args.u32(0);
        Ok(f64::from(with_state(|s| s.nodes.get(&node).map_or(0.0, |n| n.reduction()))).into())
    }
    "setRunning" => fn set_running(args) { sent(Cmd::Running { ctx: args.u32(0), running: args.bool(1) }) }
    "closeContext" => fn close_context(args) {
        let ctx = args.u32(0);
        with_state(|state| state.clocks.remove(&ctx));
        sent(Cmd::CloseContext { ctx })
    }
    "time" => fn time(args) {
        let ctx = args.u32(0);
        Ok(with_state(|s| s.clocks.get(&ctx).map_or(0.0, |c| c.seconds())).into())
    }
    "createNode" => fn create_node(args) {
        let (ctx, node) = (args.u32(0), args.u32(1));
        let Some(kind) = Kind::from_code(args.u32(2)) else { return Err(Error::new(ErrorKind::Type, "audio.createNode: unknown kind")) };
        let shared = Arc::new(Shared::new(kind));
        with_state(|s| s.nodes.insert(node, shared.clone()));
        sent(Cmd::CreateNode { ctx, node, kind, shared })
    }
    "connect" => fn connect(args) {
        let (from, to) = (args.u32(0), args.u32(1));
        sent(Cmd::Connect { from, to, param: int(args, 2) })
    }
    "disconnect" => fn disconnect(args) {
        let from = args.u32(0);
        let to = int(args, 1) as i64;
        sent(Cmd::Disconnect { from, to, param: int(args, 2) })
    }
    "automate" => fn automate(args) {
        let (node, param, code) = (args.u32(0), args.u32(1) as usize, args.u32(2));
        let value = args.f64(3) as f32;
        let at = args.f64(4);
        let extra = args.f64(5);
        let op = match code {
            0 => ParamOp::Value(value),
            1 => ParamOp::SetAt(value, at),
            2 => ParamOp::Linear(value, at),
            3 => ParamOp::Exponential(value, at),
            4 => ParamOp::Target(value, at, extra),
            5 => ParamOp::Cancel(at),
            6 => ParamOp::CancelAndHold(at),
            _ => return Err(Error::new(ErrorKind::Type, "audio.automate: unknown op")),
        };
        sent(Cmd::Node { node, op: NodeOp::Param(param, op) })
    }
    "paramValue" => fn param_value(args) {
        let (node, param) = (args.u32(0), args.u32(1) as usize);
        Ok(f64::from(with_state(|s| s.nodes.get(&node).map_or(0.0, |n| n.param(param)))).into())
    }
    "setWave" => fn set_wave(args) {
        let (node, wave, rate) = (args.u32(0), Wave::from_code(args.u32(1)), finite(args, 2));
        let key = (wave, rate.to_bits());
        let cached = with_state(|s| s.basic.get(&key).and_then(Weak::upgrade));
        let wave = cached.or_else(|| {
            let budget = with_state(|s| s.budget.clone());
            let built = Arc::new(PeriodicWave::basic(wave, rate, &budget)?);
            with_state(|s| {
                s.basic.retain(|_, w| w.strong_count() > 0);
                s.basic.insert(key, Arc::downgrade(&built));
            });
            Some(built)
        });
        let made = wave.is_some();
        if let Some(wave) = wave {
            send(Cmd::Node { node, op: NodeOp::Periodic(wave) });
        }
        Ok(made.into())
    }
    "setPeriodicWave" => fn set_periodic_wave(args) {
        let (node, wave) = (args.u32(0), args.u32(1));
        match with_state(|state| state.waves.get(&wave).cloned()) {
            Some(wave) => sent(Cmd::Node { node, op: NodeOp::Periodic(wave) }),
            None => Ok(Value::Undefined),
        }
    }
    "releasePeriodicWave" => fn release_periodic_wave(args) {
        let id = args.u32(0);
        with_state(|s| s.waves.remove(&id));
        Ok(Value::Undefined)
    }
    "setLoop" => fn set_loop(args) {
        let node = args.u32(0);
        let looping = args.bool(1);
        let (start, end) = (finite(args, 2), finite(args, 3));
        sent(Cmd::Node { node, op: NodeOp::Loop { looping, start, end } })
    }
    "setPanner" => fn set_panner(args) {
        let node = args.u32(0);
        let hrtf = args.bool(1);
        let distance = spatial::DistanceModel::from_code(args.u32(2));
        let [ref_distance, max_distance, rolloff, cone_inner, cone_outer, cone_outer_gain] = [3, 4, 5, 6, 7, 8].map(|i| finite(args, i));
        let config = spatial::PannerConfig { hrtf, distance, ref_distance, max_distance, rolloff, cone_inner, cone_outer, cone_outer_gain };
        sent(Cmd::Node { node, op: NodeOp::Panner(config) })
    }
    "setBuffer" => fn set_buffer(args) {
        let (node, buffer) = (args.u32(0), args.u32(1));
        sent(Cmd::Node { node, op: NodeOp::Buffer(with_state(|state| state.buffers.get(&buffer).cloned())) })
    }
    "start" => fn start(args) {
        let (node, when, offset, duration) = (args.u32(0), args.f64(1), finite(args, 2), args.f64(3));
        sent(Cmd::Node { node, op: NodeOp::Start { when, offset, duration: (duration >= 0.0).then_some(duration) } })
    }
    "stop" => fn stop(args) {
        let node = args.u32(0);
        sent(Cmd::Node { node, op: NodeOp::Stop(args.f64(1)) })
    }
    "release" => fn release(args) {
        let node = args.u32(0);
        with_state(|state| {
            state.nodes.remove(&node);
            state.spectra.remove(&node);
        });
        sent(Cmd::Node { node, op: NodeOp::Release })
    }
    "releaseBuffer" => fn release_buffer(args) {
        let buffer = args.u32(0);
        with_state(|s| s.buffers.remove(&buffer));
        Ok(Value::Undefined)
    }
    "media" => fn media(args) {
        let (media, code) = (args.u32(0), args.u32(1));
        let value = finite(args, 2);
        let op = match code {
            0 => MediaOp::Play,
            1 => MediaOp::Pause,
            2 => MediaOp::Seek(value),
            3 => MediaOp::Volume(value as f32),
            4 => MediaOp::Loop(value != 0.0),
            5 => MediaOp::Rate(value),
            _ => return Err(Error::new(ErrorKind::Type, "audio.media: unknown op")),
        };
        if let MediaOp::Seek(seconds) = op {
            with_state(|s| {
                if let Some(t) = s.media.get(&media) {
                    t.store(seconds.to_bits(), Ordering::Release);
                }
            });
        }
        sent(Cmd::Media { media, op })
    }
    "mediaTime" => fn media_time(args) {
        let media = args.u32(0);
        Ok(with_state(|s| s.media.get(&media).map_or(0.0, |t| f64::from_bits(t.load(Ordering::Acquire)))).into())
    }
    "closeMedia" => fn close_media(args) {
        let media = args.u32(0);
        with_state(|state| {
            state.media.remove(&media);
            state.videos.remove(&media);
        });
        sent(Cmd::CloseMedia { media })
    }
    "present" => fn present(args) {
        let media = args.u32(0);
        Ok(match shown(media) {
            Some(true) => 2,
            Some(false) => 1,
            None => 0,
        }
        .into())
    }
    "videoSize" => fn video_size(args) {
        let media = args.u32(0);
        let (width, height) = with_state(|s| s.videos.get(&media).and_then(|v| v.picture.size)).unwrap_or((0, 0));
        Ok(Value::Array(vec![width.into(), height.into()]))
    }
    "clearVideo" => fn clear_video(args) {
        Picture::new(args.u32(0), None).clear();
        Ok(Value::Undefined)
    }
    "openStream" => fn open_stream(args) {
        let (media, node) = (args.u32(0), args.u32(1));
        let (video, audio) = (crate::host::capture::source(args.u32(2)), crate::host::capture::source(args.u32(3)));
        let Some(web) = web() else { return Err(no_output()) };
        let time = Arc::new(AtomicU64::new(0f64.to_bits()));
        with_state(|s| s.media.insert(media, time.clone()));
        let has_audio = audio.is_some();
        output::send(Ctl::Cmd(web, Cmd::AddMedia { media, stream: Box::new(live::LiveSound::new(audio)), time }));
        let (mut width, mut height) = (0, 0);
        if let Some(capture) = video {
            let mut picture = Picture::new(node, crate::gpu::Gpu::shared());
            let mut seq = 0;
            if let Some((latest, frame)) = capture.frame() {
                picture.show(&frame);
                seq = latest;
            }
            (width, height) = picture.size.unwrap_or((0, 0));
            with_state(|s| s.videos.insert(media, Video { feed: Feed::Live { capture, seq, black: false }, picture }));
        }
        Ok(Value::Object(vec![
            ("duration", f64::INFINITY.into()),
            ("width", f64::from(width).into()),
            ("height", f64::from(height).into()),
            ("audio", f64::from(u8::from(has_audio)).into()),
        ]))
    }
    "streamEnabled" => fn stream_enabled(args) {
        let (media, enabled) = (args.u32(0), args.bool(1));
        with_state(|s| {
            let Some(video) = s.videos.get_mut(&media) else { return };
            let Feed::Live { black, seq, .. } = &mut video.feed else { return };
            *black = !enabled;
            *seq = 0;
            if !enabled {
                video.picture.black();
            }
        });
        Ok(Value::Undefined)
    }
    "streamNode" => fn stream_node(args) {
        let (node, source) = (args.u32(0), args.u32(1));
        let tap = crate::host::capture::source(source).map(|capture| Box::new(live::LiveTap::new(capture)));
        sent(Cmd::Node { node, op: NodeOp::Stream(tap) })
    }
}

fn shown(media: u32) -> Option<bool> {
    with_state(|s| {
        let time = s.media.get(&media).map(|t| f64::from_bits(t.load(Ordering::Acquire)))?;
        let video = s.videos.get_mut(&media)?;
        match &mut video.feed {
            Feed::File { player, epoch } => {
                let now = player.epoch();
                let frame = if now != *epoch {
                    let frame = player.first_frame(Duration::ZERO);
                    if frame.is_some() {
                        *epoch = now;
                    }
                    frame
                } else {
                    player.frame_at(time)
                };
                Some(video.picture.show(&frame?))
            }
            Feed::Live { black: true, .. } => None,
            Feed::Live { capture, seq, .. } => {
                let (latest, frame) = capture.frame()?;
                if latest == *seq {
                    return None;
                }
                *seq = latest;
                Some(video.picture.show(&frame))
            }
        }
    })
}

fn set_curve(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, _: v8::ReturnValue) {
    send(Cmd::Node { node: arg_u32(scope, &args, 0), op: NodeOp::Curve(floats(args.get(1)).map(Into::into)) });
}

fn floats(value: v8::Local<v8::Value>) -> Option<Vec<f32>> {
    bind::with_bytes(value, |bytes| bytes.as_chunks::<4>().0.iter().map(|b| f32::from_ne_bytes(*b)).collect())
}

fn create_periodic_wave(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    let id = arg_u32(scope, &args, 0);
    let (Some(real), Some(imag)) = (floats(args.get(1)), floats(args.get(2))) else {
        return bind::throw_type_error(scope, "audio.createPeriodicWave: real and imag must be Float32Arrays");
    };
    let normalize = arg_bool(scope, &args, 3);
    let rate = bind::arg_f64(scope, &args, 4);
    let rate = if rate.is_finite() { rate } else { 0.0 };
    let budget = with_state(|s| s.budget.clone());
    let wave = (rate > 0.0).then(|| PeriodicWave::new(&real, &imag, normalize, rate, &budget)).flatten();
    rv.set_bool(wave.is_some());
    if let Some(wave) = wave {
        with_state(|s| s.waves.insert(id, Arc::new(wave)));
    }
}

fn start_rendering(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    let (ctx, buffer) = (bind::arg_u32(scope, &args, 0), bind::arg_u32(scope, &args, 1));
    let taken = with_state(|s| {
        let offline = s.offline_contexts.remove(&ctx)?;
        let graph = s.offline.take_graph(ctx)?;
        s.offline_nodes.retain(|_, c| *c != ctx);
        Some((offline, graph, s.clocks.get(&ctx)?.clone()))
    });
    let Some((offline, graph, clock)) = taken else {
        return bind::throw_error(scope, "audio.startRendering: not an offline context that has yet to render");
    };
    let budget = with_state(|s| s.budget.clone());
    let Some(ticket) = Ticket::take(&budget, offline.length * offline.channels) else {
        let message = bind::string(scope, "this page already holds too much audio (offline renders, delay lines, convolvers)");
        let error = v8::Exception::range_error(scope, message);
        let resolver = v8::PromiseResolver::new(scope).expect("a promise resolver");
        resolver.reject(scope, error);
        return rv.set(resolver.get_promise(scope).into());
    };
    renderers().run(
        scope,
        &mut rv,
        move || {
            let rendered = render_offline(graph, offline, clock, &ticket.budget().cancelled);
            (buffer, rendered, ticket)
        },
        |scope, resolver, (buffer, rendered, _ticket)| {
            let (data, ended) = match rendered {
                Ok(rendered) => rendered,
                Err(message) => {
                    let message = bind::string(scope, &message);
                    let error = v8::Exception::range_error(scope, message);
                    resolver.reject(scope, error);
                    return;
                }
            };
            let fields = [("length", data.len() as f64), ("sampleRate", data.rate), ("numberOfChannels", data.channels.len() as f64)];
            with_state(|s| s.buffers.insert(buffer, Arc::new(data)));
            let ended_list = v8::Array::new(scope, ended.len() as i32);
            for (i, id) in ended.iter().enumerate() {
                let id = v8::Integer::new_from_unsigned(scope, *id);
                ended_list.set_index(scope, i as u32, id.into());
            }
            let mut values: Vec<(&str, v8::Local<v8::Value>)> = fields.iter().map(|(name, value)| (*name, v8::Number::new(scope, *value).into())).collect();
            values.push(("ended", ended_list.into()));
            let obj = bind::object(scope, &values);
            resolver.resolve(scope, obj.into());
        },
    );
}

fn automate_curve(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, _: v8::ReturnValue) {
    let (node, param) = (bind::arg_u32(scope, &args, 0), bind::arg_u32(scope, &args, 1) as usize);
    let Some(values) = floats(args.get(2)) else {
        return bind::throw_type_error(scope, "audio.automateCurve: values must be a Float32Array");
    };
    let (at, duration) = (bind::arg_f64(scope, &args, 3), bind::arg_f64(scope, &args, 4));
    send(Cmd::Node { node, op: NodeOp::Param(param, ParamOp::Curve(values.into(), at, duration)) });
}

fn biquad_response(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    let kind = biquad::FilterType::from_code(bind::arg_u32(scope, &args, 0));
    let [frequency, detune, q, gain] = [1, 2, 3, 4].map(|i| bind::arg_f64(scope, &args, i) as f32);
    let rate = bind::arg_f64(scope, &args, 5);
    let Some(frequencies) = floats(args.get(6)) else {
        return bind::throw_type_error(scope, "audio.biquadResponse: frequencies must be a Float32Array");
    };
    let c = biquad::Coefficients::of(kind, frequency, detune, q, gain, rate);
    let n = frequencies.len();
    let mut out = vec![f32::NAN; 2 * n];
    for (i, f) in frequencies.iter().enumerate() {
        let f = f64::from(*f);
        if !(0.0..=rate / 2.0).contains(&f) {
            continue;
        }
        let omega = -std::f64::consts::PI * f64::from((f / (rate / 2.0)) as f32);
        let z = Complex64::new(omega.cos(), omega.sin());
        let numerator = c.b0 + (c.b1 + c.b2 * z) * z;
        let denominator = 1.0 + (c.a1 + c.a2 * z) * z;
        let response = numerator / denominator;
        out[i] = response.norm() as f32;
        out[n + i] = response.im.atan2(response.re) as f32;
    }
    let array = bind::float32_array(scope, &out);
    rv.set(array.into());
}

fn analyse(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    let (node, what) = (bind::arg_u32(scope, &args, 0), bind::arg_u32(scope, &args, 1));
    let fft_size = (bind::arg_u32(scope, &args, 2) as usize).clamp(32, analyser::MAX_FFT);
    let smoothing = bind::arg_f64(scope, &args, 3).clamp(0.0, 1.0) as f32;
    let (min, max) = (bind::arg_f64(scope, &args, 4) as f32, bind::arg_f64(scope, &args, 5) as f32);
    let Some(shared) = with_state(|s| s.nodes.get(&node).cloned()) else { return };
    let mut samples = vec![0.0; fft_size];
    let written = {
        let Some(tap) = shared.tap.as_ref().and_then(|t| t.lock().ok()) else { return };
        tap.latest(fft_size, &mut samples);
        tap.written
    };
    let values = if what < 2 { samples } else { with_state(|s| s.spectra.entry(node).or_default().decibels(samples, written, smoothing).to_vec()) };
    let array: v8::Local<v8::Value> = match what {
        0 | 2 => bind::float32_array(scope, &values).into(),
        1 => bind::uint8_array(scope, values.iter().map(|v| analyser::byte_time(*v)).collect()).into(),
        _ => bind::uint8_array(scope, values.iter().map(|v| analyser::byte_frequency(*v, min, max)).collect()).into(),
    };
    rv.set(array);
}

type Fields = [(&'static str, f64); 3];

fn settle(scope: &mut v8::PinScope, resolver: v8::Local<v8::PromiseResolver>, result: Result<Fields, String>) {
    match result {
        Ok(fields) => {
            let fields: [(&str, v8::Local<v8::Value>); 3] = fields.map(|(name, value)| (name, v8::Number::new(scope, value).into()));
            let obj = bind::object(scope, &fields);
            resolver.resolve(scope, obj.into());
        }
        Err(message) => {
            let message = bind::string(scope, &message);
            let error = v8::Exception::error(scope, message);
            resolver.reject(scope, error);
        }
    }
}

fn decode(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    let buffer = bind::arg_u32(scope, &args, 0);
    let Some(bytes) = bind::bytes(args.get(1)) else {
        return bind::throw_type_error(scope, "audio.decode: not bytes");
    };
    let bytes: Arc<[u8]> = bytes.into();
    let rate = bind::arg_f64(scope, &args, 2);
    let rate = if (3000.0..=768_000.0).contains(&rate) { rate } else { RATE };
    offload::run(
        scope,
        &mut rv,
        "acde-decode",
        move || (buffer, decode::decode_all(bytes, rate)),
        |scope, resolver, (buffer, result)| {
            let result = result.map(|data| {
                let fields: Fields = [("length", data.len() as f64), ("sampleRate", data.rate), ("numberOfChannels", data.channels.len() as f64)];
                with_state(|s| s.buffers.insert(buffer, Arc::new(data)));
                fields
            });
            settle(scope, resolver, result);
        },
    );
}

fn create_buffer(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, _: v8::ReturnValue) {
    let buffer = bind::arg_u32(scope, &args, 0);
    let rate = bind::arg_f64(scope, &args, 1);
    let Ok(list) = v8::Local::<v8::Array>::try_from(args.get(2)) else {
        return bind::throw_type_error(scope, "audio.createBuffer: channels must be an array");
    };
    let mut channels = Vec::new();
    for i in 0..list.length() {
        let Some(channel) = list.get_index(scope, i).and_then(floats) else {
            return bind::throw_type_error(scope, "audio.createBuffer: a channel is not a Float32Array");
        };
        channels.push(channel);
    }
    if !(rate.is_finite() && rate > 0.0) {
        return bind::throw_type_error(scope, "audio.createBuffer: bad sample rate");
    }
    with_state(|s| s.buffers.insert(buffer, Arc::new(AudioData { rate, channels })));
}

fn channel_data(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    let buffer = bind::arg_u32(scope, &args, 0);
    let data = with_state(|s| s.buffers.get(&buffer).cloned());
    let channels = data.as_ref().map_or(&[][..], |d| &d.channels[..]);
    let list = v8::Array::new(scope, channels.len() as i32);
    for (i, channel) in channels.iter().enumerate() {
        let array = bind::float32_array(scope, channel);
        list.set_index(scope, i as u32, array.into());
    }
    rv.set(list.into());
}

fn open_media(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    let media = bind::arg_u32(scope, &args, 0);
    let Some(bytes) = bind::bytes(args.get(1)) else {
        return bind::throw_type_error(scope, "audio.openMedia: not bytes");
    };
    let Some(web) = web() else {
        return bind::throw_error(scope, "NotSupportedError: no audio output");
    };
    let time = Arc::new(AtomicU64::new(0f64.to_bits()));
    with_state(|s| s.media.insert(media, time.clone()));
    let bytes: Arc<[u8]> = bytes.into();
    let open = move || -> (u32, Result<Fields, String>) {
        let opened = decode::MediaStream::open(bytes).map(|stream| {
            let fields: Fields = [("duration", stream.duration), ("sampleRate", stream.rate), ("numberOfChannels", stream.channels as f64)];
            output::send(Ctl::Cmd(web, Cmd::AddMedia { media, stream: Box::new(stream), time }));
            fields
        });
        (media, opened)
    };
    offload::run(scope, &mut rv, "acde-decode", open, |scope, resolver, (media, result)| {
        if result.is_ok() && !with_state(|s| s.media.contains_key(&media)) {
            send(Cmd::CloseMedia { media });
        }
        settle(scope, resolver, result);
    });
}

struct Open {
    media: u32,
    node: u32,
    player: Arc<crate::media::Player>,
    gpu: Option<Arc<crate::gpu::Gpu>>,
    first: Option<crate::media::Frame>,
    epoch: u64,
}

fn open_video(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    let (media, node) = (bind::arg_u32(scope, &args, 0), bind::arg_u32(scope, &args, 1));
    let source: crate::media::Source = match bind::bytes(args.get(2)) {
        Some(bytes) => Arc::<[u8]>::from(bytes).into(),
        None if args.get(2).is_string() => match crate::host::dom::open_asset(&bind::arg_string(scope, &args, 2)) {
            Some(file) => file.into(),
            None => return rv.set_null(),
        },
        None => return bind::throw_type_error(scope, "audio.openVideo: neither bytes nor a URL"),
    };
    let Some(web) = web() else {
        return bind::throw_error(scope, "NotSupportedError: no audio output");
    };
    let time = Arc::new(AtomicU64::new(0f64.to_bits()));
    with_state(|s| s.media.insert(media, time.clone()));
    let open = move || -> Result<Open, String> {
        let player = Arc::new(crate::media::Player::open(source)?);
        let video = player.info().video;
        let epoch = player.epoch();
        let first = if video { player.first_frame(Duration::from_secs(10)) } else { None };
        if let Some(e) = player.error() {
            return Err(e);
        }
        let gpu = if video { crate::gpu::Gpu::shared() } else { None };
        output::send(Ctl::Cmd(web, Cmd::AddMedia { media, stream: Box::new(VideoSound::new(player.clone())), time }));
        Ok(Open { media, node, player, gpu, first, epoch })
    };
    offload::run(scope, &mut rv, "acde-video", open, opened);
}

fn opened(scope: &mut v8::PinScope, resolver: v8::Local<v8::PromiseResolver>, result: Result<Open, String>) {
    let result = result.map(|open| {
        let info = open.player.info().clone();
        let mut picture = Picture::new(open.node, open.gpu);
        let live = with_state(|s| s.media.contains_key(&open.media));
        if !live {
            send(Cmd::CloseMedia { media: open.media });
        } else if let Some(frame) = open.first {
            picture.show(&frame);
        }
        let (width, height) = if info.video { picture.size.unwrap_or((info.width, info.height)) } else { (0, 0) };
        if live {
            with_state(|s| s.videos.insert(open.media, Video { feed: Feed::File { player: open.player, epoch: open.epoch }, picture }));
        }
        [("duration", info.duration), ("width", f64::from(width)), ("height", f64::from(height)), ("audio", f64::from(u8::from(info.audio)))]
    });
    match result {
        Ok(fields) => {
            let fields: Vec<(&str, v8::Local<v8::Value>)> = fields.iter().map(|&(name, value)| (name, v8::Number::new(scope, value).into())).collect();
            let obj = bind::object(scope, &fields);
            resolver.resolve(scope, obj.into());
        }
        Err(message) => {
            let message = bind::string(scope, &message);
            let error = v8::Exception::error(scope, message);
            resolver.reject(scope, error);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn graph(rate: f64, stop: Option<f64>) -> Graph {
        let mut graph = Graph::new(rate, 1);
        graph::tests::oscillator(&mut graph, 2, Wave::Sine);
        graph.node(2, NodeOp::Param(0, ParamOp::Value(1000.0)));
        graph.connect(2, 1, None);
        graph.node(2, NodeOp::Start { when: 0.0, offset: 0.0, duration: None });
        if let Some(at) = stop {
            graph.node(2, NodeOp::Stop(at));
        }
        graph
    }

    #[test]
    fn an_offline_render_has_the_length_rate_and_channels_asked_for() {
        let clock = Arc::new(Clock::offline(24000.0));
        let (data, ended) = render_offline(graph(24000.0, None), Offline { channels: 2, length: 1000 }, clock.clone(), &AtomicBool::new(false)).unwrap();
        assert_eq!((data.rate, data.channels.len(), data.len()), (24000.0, 2, 1000));
        assert_eq!(data.channels[0], data.channels[1], "a mono oscillator reaches both channels");
        let crossings = data.channels[0].windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count();
        assert!((40..=42).contains(&crossings), "1000 Hz for 1000 frames at 24 kHz is about 41 periods, got {crossings}");
        assert_eq!(clock.seconds(), 1024.0 / 24000.0, "the clock stops at the last rendered quantum");
        assert!(ended.is_empty());
    }

    #[test]
    fn a_mono_render_mixes_down_and_a_stopped_source_ends() {
        let (data, ended) =
            render_offline(graph(48000.0, Some(0.001)), Offline { channels: 1, length: 300 }, Arc::new(Clock::offline(48000.0)), &AtomicBool::new(false))
                .unwrap();
        assert_eq!((data.channels.len(), data.len()), (1, 300));
        assert!(data.channels[0][..48].iter().any(|v| v.abs() > 0.5), "the oscillator sounds before it stops");
        assert!(data.channels[0][48..].iter().all(|v| *v == 0.0), "and is silent from its stop time on");
        assert_eq!(ended, [2]);
    }

    #[test]
    fn a_cancelled_render_stops() {
        let cancelled = AtomicBool::new(true);
        let stopped = render_offline(graph(48000.0, None), Offline { channels: 1, length: 1000 }, Arc::new(Clock::offline(48000.0)), &cancelled);
        assert!(stopped.is_err_and(|e| e.contains("gone")));
    }
}
