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

use crate::host::binding::{Args, Buffer, Callback, Error, ErrorKind, Executor, Input, Later, Runner, Store, Value, Values, View};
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
    writers: HashMap<u32, crate::media::capture::Writer>,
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

fn renderers() -> Arc<dyn Executor> {
    static POOL: OnceLock<Arc<offload::Pool>> = OnceLock::new();
    POOL.get_or_init(|| Arc::new(offload::Pool::new("acde-offline-audio", RENDERERS))).clone()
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

impl Drop for State {
    fn drop(&mut self) {
        self.budget.cancelled.store(true, Ordering::Relaxed);
        if self.web != 0 {
            output::send(Ctl::Close(self.web));
        }
    }
}

crate::host::realm::realm_local! {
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

pub(crate) fn values() -> Values {
    let types = crate::media::TYPES.iter().map(|kind| Value::from(*kind)).collect();
    vec![("sampleRate", RATE.into()), ("videoTypes", Value::Array(types))]
}

pub fn clear() {
    let state = with_state(std::mem::take);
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
    "setCurve" => fn set_curve(args) {
        let node = args.u32(0);
        let curve = args.read_elements::<f32, _>(1, |v: &[f32]| Arc::<[f32]>::from(v));
        sent(Cmd::Node { node, op: NodeOp::Curve(curve) })
    }
    "createPeriodicWave" => fn create_periodic_wave(args) {
        let id = args.u32(0);
        let (Some(real), Some(imag)) = (args.read_elements::<f32, _>(1, |v: &[f32]| v.to_vec()), args.read_elements::<f32, _>(2, |v: &[f32]| v.to_vec())) else {
            return Err(Error::new(ErrorKind::Type, "audio.createPeriodicWave: real and imag must be Float32Arrays"));
        };
        let normalize = args.bool(3);
        let rate = finite(args, 4);
        let budget = with_state(|s| s.budget.clone());
        let wave = (rate > 0.0).then(|| PeriodicWave::new(&real, &imag, normalize, rate, &budget)).flatten();
        let made = wave.is_some();
        if let Some(wave) = wave {
            with_state(|s| s.waves.insert(id, Arc::new(wave)));
        }
        Ok(made.into())
    }
    "automateCurve" => fn automate_curve(args) {
        let (node, param) = (args.u32(0), args.u32(1) as usize);
        let Some(values) = args.read_elements::<f32, _>(2, |v: &[f32]| Arc::<[f32]>::from(v)) else {
            return Err(Error::new(ErrorKind::Type, "audio.automateCurve: values must be a Float32Array"));
        };
        let (at, duration) = (args.f64(3), args.f64(4));
        sent(Cmd::Node { node, op: NodeOp::Param(param, ParamOp::Curve(values, at, duration)) })
    }
    "biquadResponse" => fn biquad_response(args) {
        let kind = biquad::FilterType::from_code(args.u32(0));
        let [frequency, detune, q, gain] = [1, 2, 3, 4].map(|i| args.f64(i) as f32);
        let rate = args.f64(5);
        let c = biquad::Coefficients::of(kind, frequency, detune, q, gain, rate);
        let Some(out) = args.read_elements::<f32, _>(6, |frequencies| response(&c, rate, frequencies)) else {
            return Err(Error::new(ErrorKind::Type, "audio.biquadResponse: frequencies must be a Float32Array"));
        };
        Ok(Value::Buffer(Buffer::elements(out)))
    }
    "analyse" => fn analyse(args) {
        let (node, what) = (args.u32(0), args.u32(1));
        let fft_size = (args.u32(2) as usize).clamp(32, analyser::MAX_FFT);
        let smoothing = args.f64(3).clamp(0.0, 1.0) as f32;
        let (min, max) = (args.f64(4) as f32, args.f64(5) as f32);
        let Some(shared) = with_state(|s| s.nodes.get(&node).cloned()) else { return Ok(Value::Undefined) };
        let mut samples = vec![0.0; fft_size];
        let written = {
            let Some(tap) = shared.tap.as_ref().and_then(|t| t.lock().ok()) else { return Ok(Value::Undefined) };
            tap.latest(fft_size, &mut samples);
            tap.written
        };
        let values = if what < 2 { samples } else { with_state(|s| s.spectra.entry(node).or_default().decibels(samples, written, smoothing).to_vec()) };
        Ok(Value::Buffer(match what {
            0 | 2 => Buffer::elements(values),
            1 => Buffer::new(Store::Owned(values.iter().map(|v| analyser::byte_time(*v)).collect()), View::Uint8),
            _ => Buffer::new(Store::Owned(values.iter().map(|v| analyser::byte_frequency(*v, min, max)).collect()), View::Uint8),
        }))
    }
    "startRendering" => fn start_rendering(args) {
        let (ctx, buffer) = (args.u32(0), args.u32(1));
        let taken = with_state(|s| {
            let offline = s.offline_contexts.remove(&ctx)?;
            let graph = s.offline.take_graph(ctx)?;
            s.offline_nodes.retain(|_, c| *c != ctx);
            Some((offline, graph, s.clocks.get(&ctx)?.clone()))
        });
        let Some((offline, graph, clock)) = taken else {
            return Err(Error::new(ErrorKind::Error, "audio.startRendering: not an offline context that has yet to render"));
        };
        let budget = with_state(|s| s.budget.clone());
        let ticket = Ticket::take(&budget, offline.length * offline.channels);
        let work = move || {
            let Some(ticket) = ticket else {
                return Err(Error::new(ErrorKind::Range, "this page already holds too much audio (offline renders, delay lines, convolvers)"));
            };
            let rendered = render_offline(graph, offline, clock, &ticket.budget().cancelled).map_err(|message| Error::new(ErrorKind::Range, message))?;
            Ok((rendered, ticket))
        };
        let finish = move |((data, ended), _ticket): ((AudioData, Vec<u32>), Ticket)| {
            let fields = buffer_fields(&data);
            with_state(|s| s.buffers.insert(buffer, Arc::new(data)));
            let mut fields: Vec<(&'static str, Value)> = fields.into_iter().map(|(name, value)| (name, value.into())).collect();
            fields.push(("ended", Value::Array(ended.into_iter().map(Value::from).collect())));
            Ok(Value::Object(fields))
        };
        Ok(Value::Later(Later::then(Runner::On(renderers()), work, finish)))
    }
    "decode" => fn decode(args) {
        let buffer = args.u32(0);
        let Some(bytes) = args.take(1) else { return Err(Error::new(ErrorKind::Type, "audio.decode: not bytes")) };
        let rate = args.f64(2);
        let rate = if (3000.0..=768_000.0).contains(&rate) { rate } else { RATE };
        let work = move || decode::decode_all(bytes, rate).map_err(|message| Error::new(ErrorKind::Error, message));
        let finish = move |data: AudioData| {
            let fields = buffer_fields(&data);
            with_state(|s| s.buffers.insert(buffer, Arc::new(data)));
            Ok(numbers(fields))
        };
        Ok(Value::Later(Later::then(Runner::Thread("acde-decode"), work, finish)))
    }
    "createBuffer" => fn create_buffer(args) {
        let buffer = args.u32(0);
        let rate = args.f64(1);
        let Input::Array(list) = args.input(2) else { return Err(Error::new(ErrorKind::Type, "audio.createBuffer: channels must be an array")) };
        let mut channels = Vec::with_capacity(list.len());
        for channel in &list {
            let Some(bytes) = channel.bytes() else { return Err(Error::new(ErrorKind::Type, "audio.createBuffer: a channel is not a Float32Array")) };
            channels.push(bytes.as_chunks::<4>().0.iter().map(|b| f32::from_ne_bytes(*b)).collect());
        }
        if !(rate.is_finite() && rate > 0.0) {
            return Err(Error::new(ErrorKind::Type, "audio.createBuffer: bad sample rate"));
        }
        with_state(|s| s.buffers.insert(buffer, Arc::new(AudioData { rate, channels })));
        Ok(Value::Undefined)
    }
    "channelData" => fn channel_data(args) {
        let buffer = args.u32(0);
        let data = with_state(|s| s.buffers.get(&buffer).cloned());
        let channels = data.as_ref().map_or(&[][..], |d| &d.channels[..]);
        Ok(Value::Array(channels.iter().map(|channel| Value::Buffer(Buffer::elements(channel.clone()))).collect()))
    }
    "openMedia" => fn open_media(args) {
        let (media, node) = (args.u32(0), args.u32(1));
        let taken = if args.is_string(2) {
            match asset(&args.string(2)) {
                Some(taken) => taken,
                None => return Ok(Value::Null),
            }
        } else {
            match fetched(args, 2, node) {
                Some(taken) => taken,
                None => return Err(Error::new(ErrorKind::Type, "audio.openMedia: neither bytes, a held response nor a URL")),
            }
        };
        let Some(web) = web() else { return Err(no_output()) };
        let time = Arc::new(AtomicU64::new(0f64.to_bits()));
        with_state(|s| s.media.insert(media, time.clone()));
        let work = move || {
            let (player, format) = sound(taken)?;
            let fields: Fields = [("duration", player.info().duration), ("sampleRate", format.rate), ("numberOfChannels", format.channels as f64)];
            output::send(Ctl::Cmd(web, Cmd::AddMedia { media, stream: Box::new(VideoSound::new(player)), time }));
            Ok(fields)
        };
        let finish = move |fields: Fields| {
            if !with_state(|s| s.media.contains_key(&media)) {
                send(Cmd::CloseMedia { media });
            }
            Ok(numbers(fields))
        };
        Ok(Value::Later(Later::then(Runner::Thread("acde-decode"), work, finish)))
    }
    "openVideo" => fn open_video(args) {
        let (media, node) = (args.u32(0), args.u32(1));
        let taken = if args.is_string(2) {
            match asset(&args.string(2)) {
                Some(taken) => taken,
                None => return Ok(Value::Null),
            }
        } else {
            match fetched(args, 2, node) {
                Some(taken) => taken,
                None => return Err(Error::new(ErrorKind::Type, "audio.openVideo: neither bytes, a held response nor a URL")),
            }
        };
        let Some(web) = web() else { return Err(no_output()) };
        let time = Arc::new(AtomicU64::new(0f64.to_bits()));
        with_state(|s| s.media.insert(media, time.clone()));
        let work = move || -> Result<Open, Error> {
            let (player, first, epoch, foreign) = video(taken)?;
            let gpu = if player.info().video { crate::gpu::Gpu::shared() } else { None };
            output::send(Ctl::Cmd(web, Cmd::AddMedia { media, stream: Box::new(VideoSound::new(player.clone())), time }));
            Ok(Open { media, node, player, gpu, first, epoch, foreign })
        };
        Ok(Value::Later(Later::then(Runner::Thread("acde-video"), work, |open| Ok(opened(open)))))
    }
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
    "streamOut" => fn stream_out(args) {
        let node = args.u32(0);
        let (capture, writer) = crate::media::capture::Capture::synthetic(crate::media::capture::Kind::Microphone, "MediaStreamAudioDestinationNode");
        let source = crate::host::capture::register(Arc::new(capture));
        sent(Cmd::Node { node, op: NodeOp::StreamOut(Some(Box::new(live::LiveOut::new(writer)))) })?;
        Ok(source.into())
    }
    "videoSource" => fn video_source(_args) {
        let (capture, writer) = crate::media::capture::Capture::synthetic(crate::media::capture::Kind::Camera, "canvas");
        let source = crate::host::capture::register(Arc::new(capture));
        with_state(|s| s.writers.insert(source, writer));
        Ok(source.into())
    }
    "pushFrame" => fn push_frame(args) {
        let (source, width, height) = (args.u32(0), args.u32(2), args.u32(3));
        let Some(rgba) = args.bytes(1) else { return Err(Error::new(ErrorKind::Type, "audio.pushFrame: the pixels are a BufferSource")) };
        if crate::host::binding::rgba_len(width, height) != Some(rgba.len()) {
            return Err(Error::new(ErrorKind::Range, format!("audio.pushFrame: {width}x{height} RGBA is not {} bytes", rgba.len())));
        }
        let (side, area) = crate::render::canvas_limits();
        if width == 0 || height == 0 || width > side || height > side || u64::from(width) * u64::from(height) > area {
            return Err(Error::new(ErrorKind::Range, format!("audio.pushFrame: {width}x{height} is past {side} pixels a side or {area} pixels")));
        }
        let writer = with_state(|s| s.writers.get(&source).cloned());
        if let Some(writer) = writer {
            writer.frame(crate::media::Frame { time: 0.0, width, height, rgba });
        }
        Ok(Value::Undefined)
    }
    "releaseSource" => fn release_source(args) {
        with_state(|s| s.writers.remove(&args.u32(0)));
        crate::host::capture::unregister(args.u32(0));
        Ok(Value::Undefined)
    }
    "tapOpen" => fn tap_open(args) {
        Ok(crate::host::capture::tap_open(args.u32(0)).unwrap_or(0).into())
    }
    "tapRead" => fn tap_read(args) {
        let samples = crate::host::capture::tap_read(args.u32(0)).unwrap_or_default();
        Ok(Value::Buffer(Buffer::elements(samples)))
    }
    "tapClose" => fn tap_close(args) {
        crate::host::capture::tap_close(args.u32(0));
        Ok(Value::Undefined)
    }
}

type Fields = [(&'static str, f64); 3];

fn numbers<const N: usize>(fields: [(&'static str, f64); N]) -> Value {
    Value::Object(fields.into_iter().map(|(name, value)| (name, value.into())).collect())
}

fn buffer_fields(data: &AudioData) -> Fields {
    [("length", data.len() as f64), ("sampleRate", data.rate), ("numberOfChannels", data.channels.len() as f64)]
}

fn response(c: &biquad::Coefficients, rate: f64, frequencies: &[f32]) -> Vec<f32> {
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
    out
}

fn opened(open: Open) -> Value {
    let info = open.player.info().clone();
    let mut picture = Picture::new(open.node, open.gpu).foreign(open.foreign);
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
    numbers([("duration", info.duration), ("width", f64::from(width)), ("height", f64::from(height)), ("audio", f64::from(u8::from(info.audio)))])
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

struct Open {
    media: u32,
    node: u32,
    player: Arc<crate::media::Player>,
    gpu: Option<Arc<crate::gpu::Gpu>>,
    first: Option<crate::media::Frame>,
    epoch: u64,
    foreign: bool,
}

const FIRST_WAIT: Duration = Duration::from_secs(10);

const UNLOADABLE: &str = "Failed to fetch";

fn unloadable(foreign: bool) -> impl Fn(String) -> Error {
    move |message| {
        if foreign {
            log::debug!(target: "media", "a media resource of another origin failed: {message}");
            Error::new(ErrorKind::Type, UNLOADABLE)
        } else {
            Error::new(ErrorKind::Error, message)
        }
    }
}

fn sound(taken: Result<Fetched, String>) -> Result<(Arc<crate::media::Player>, crate::media::Format), Error> {
    let Fetched { body, foreign } = taken.map_err(unloadable(true))?;
    let failed = unloadable(foreign);
    let (source, held) = body.source().map_err(&failed)?;
    let (player, format) = crate::media::Player::sound(source).map_err(&failed)?;
    let player = Arc::new(player.keeping(held));
    if !player.first_audio(FIRST_WAIT)
        && let Some(e) = player.error()
    {
        return Err(failed(e));
    }
    Ok((player, format))
}

type Opening = (Arc<crate::media::Player>, Option<crate::media::Frame>, u64, bool);

fn video(taken: Result<Fetched, String>) -> Result<Opening, Error> {
    let Fetched { body, foreign } = taken.map_err(unloadable(true))?;
    let failed = unloadable(foreign);
    let (source, held) = body.source().map_err(&failed)?;
    let player = Arc::new(crate::media::Player::open(source).map_err(&failed)?.keeping(held));
    let epoch = player.epoch();
    let first = if player.info().video { player.first_frame(FIRST_WAIT) } else { None };
    if let Some(e) = player.error() {
        return Err(failed(e));
    }
    Ok((player, first, epoch, foreign))
}

enum Body {
    Bytes(Arc<[u8]>, Option<crate::runtime::FetchHeld>),
    File(std::fs::File),
    Remote(crate::runtime::MediaResource),
}

impl Body {
    fn source(self) -> Result<(crate::media::Source, Option<crate::runtime::FetchHeld>), String> {
        match self {
            Body::Bytes(bytes, held) => Ok((bytes.into(), held)),
            Body::File(file) => Ok((file.into(), None)),
            Body::Remote(remote) => Ok((crate::media::Source::Ranged(Arc::new(remote.open()?)), None)),
        }
    }
}

struct Fetched {
    body: Body,
    foreign: bool,
}

fn asset(url: &str) -> Option<Result<Fetched, String>> {
    let file = crate::host::dom::open_asset(url)?;
    Some(Ok(Fetched { body: Body::File(file), foreign: *crate::host::origin::current().origin() != crate::host::origin::Origin::home() }))
}

fn fetched(args: &mut dyn crate::host::binding::Args, at: usize, node: u32) -> Option<Result<Fetched, String>> {
    if let Some(bytes) = args.bytes(at) {
        return Some(Ok(Fetched { body: Body::Bytes(bytes.into(), None), foreign: args.bool(at + 1) }));
    }
    let Input::Number(handle) = args.input(at) else { return None };
    if handle.fract() != 0.0 || !(0.0..=f64::from(u32::MAX)).contains(&handle) {
        return None;
    }
    Some(taken(handle as u32, node))
}

fn taken(handle: u32, node: u32) -> Result<Fetched, String> {
    match crate::host::sealed::take_for(handle, crate::runtime::FetchDestination::Media, node) {
        Some(crate::host::sealed::Sealed { body: crate::host::sealed::Body::Whole(bytes), _held, .. }) => {
            Ok(Fetched { body: Body::Bytes(bytes.into(), Some(_held)), foreign: true })
        }
        Some(crate::host::sealed::Sealed { body: crate::host::sealed::Body::Media(remote), .. }) => Ok(Fetched { body: Body::Remote(remote), foreign: true }),
        None => Err("the media response is no longer held, or was fetched for another element".into()),
    }
}

#[cfg(test)]
mod frame_tests;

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
    fn a_pushed_frame_whose_size_overflows_is_refused() {
        crate::host::j8web::test_page(
            &[("audio", AUDIO)],
            || {},
            |eval| {
                let pushed = "(() => { try { audio.pushFrame(1, new Uint8Array(0), 2 ** 31, 2 ** 31); return 'taken' } catch (e) { return e.name } })()";
                assert_eq!(eval(pushed), "RangeError");
            },
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_media_resource_of_another_origin_fails_with_one_message_whatever_went_wrong() {
        use crate::host::backend::tests::held_media;
        let leak = |head: &str, body: &[u8]| -> &'static [u8] { Box::leak([head.as_bytes(), body].concat().into_boxed_slice()) };
        let wav = crate::media::wav(48_000, 2, 440.0, 1.0);
        let truncated = leak("HTTP/1.1 200 OK\r\ncontent-type: audio/wav\r\ncontent-length: 300000\r\nconnection: close\r\n\r\n", &wav[..600]);
        let page = b"<!doctype html><title>J8PROBE intranet</title><p>not a sound at all, but a page that is long enough to sniff past</p>";
        let html = leak(&format!("HTTP/1.1 200 OK\r\ncontent-type: audio/mpeg\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", page.len()), page);
        let unsized_html = leak("HTTP/1.1 200 OK\r\ncontent-type: audio/mpeg\r\nconnection: close\r\n\r\n", page);
        let mut seen = Vec::new();
        for (what, reply) in [("truncated", truncated), ("html", html), ("html held whole", unsized_html)] {
            for (destination, open) in [("audio", true), ("video", false)] {
                let handle = held_media(reply, destination, 7).unwrap_or_else(|| panic!("{what}: held for the {destination}"));
                let failed = if open { sound(taken(handle, 7)).err() } else { video(taken(handle, 7)).err() };
                let failed = failed.unwrap_or_else(|| panic!("{what} {destination}: it opened"));
                seen.push((what, destination, failed.kind, failed.message));
                let gone = if open { sound(taken(handle, 7)).err() } else { video(taken(handle, 7)).err() };
                let gone = gone.expect("a handle is taken once");
                seen.push(("taken again", destination, gone.kind, gone.message));
            }
        }
        let packaged = std::env::temp_dir().join(format!("acde-packaged-page-{}.mp3", std::process::id()));
        std::fs::write(&packaged, page).unwrap();
        for (destination, open) in [("audio", true), ("video", false)] {
            let file = Ok(Fetched { body: Body::File(std::fs::File::open(&packaged).unwrap()), foreign: true });
            let failed = if open { sound(file).err() } else { video(file).err() };
            let failed = failed.unwrap_or_else(|| panic!("a packaged page opened as {destination}"));
            seen.push(("a packaged file opened from another origin", destination, failed.kind, failed.message));
        }
        for (what, destination, kind, message) in &seen {
            assert_eq!((kind, message.as_str()), (&ErrorKind::Type, UNLOADABLE), "{what} {destination}");
        }
        let own: Arc<[u8]> = Arc::from(&page[..]);
        let failed = sound(Ok(Fetched { body: Body::Bytes(own, None), foreign: false })).err().expect("not audio");
        assert_ne!(failed.message, UNLOADABLE, "the page's own bytes keep their detail");
        assert_eq!(failed.kind, ErrorKind::Error, "and fail as an error of their own, not as a failed fetch");
        _ = std::fs::remove_file(&packaged);
        crate::host::sealed::clear();
    }

    #[test]
    fn a_cancelled_render_stops() {
        let cancelled = AtomicBool::new(true);
        let stopped = render_offline(graph(48000.0, None), Offline { channels: 1, length: 1000 }, Arc::new(Clock::offline(48000.0)), &cancelled);
        assert!(stopped.is_err_and(|e| e.contains("gone")));
    }
}
