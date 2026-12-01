use std::ops::RangeInclusive;

use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_audio::prelude::AudioEncoderExt;

use super::super::bitstream::{self, Codec};
use super::super::pcm::{self, Clock, Decoded};
use super::super::{Chunk, Config, Encoded, Input, Output, Session, Sound, Waker};
use super::{Pipe, Role, Times, make, pick, strict};

const OPUS_RATE: u32 = 48_000;
const AAC_LC: u8 = 2;
const AAC_OBJECTS: [u8; 3] = [AAC_LC, 5, 29];
const AAC_FRAMES: u32 = 1024;
const MAX_CHANNELS: u32 = 8;
const MAX_ENCODED_CHANNELS: u32 = 2;
const RATES: RangeInclusive<u32> = 1..=768_000;
const FLAC_LAST_STREAMINFO: [u8; 4] = [0x80, 0, 0, 34];
const OPUS_DURATIONS: [(u32, &str); 6] = [(2_500, "2.5"), (5_000, "5"), (10_000, "10"), (20_000, "20"), (40_000, "40"), (60_000, "60")];
const OPUS_DEFAULT_DURATION: u32 = 20_000;
const OPUS_BITRATES: RangeInclusive<u64> = 4_000..=650_000;
const OPUS_PADDING: u64 = 2_880;
const KNOWN_DELAYS: [(&str, u32); 1] = [("avenc_aac", 1024)];
const AAC_ENCODERS: [&str; 1] = ["avenc_aac"];
const OPUS_ENCODERS: [&str; 1] = ["opusenc"];

struct Stream {
    caps: gst::Caps,
    adts: bool,
    pre_skip: u32,
}

fn mpeg_audio_version(rate: u32) -> i32 {
    match rate {
        32_000 | 44_100 | 48_000 => 1,
        16_000 | 22_050 | 24_000 => 2,
        _ => 3,
    }
}

fn stream(codec: Codec, config: &Config, first: Option<&[u8]>) -> Result<Stream, String> {
    let Config::AudioDecoder { codec: name, sample_rate, channels, description } = config else { return Err("not an audio decoder".into()) };
    let (rate, channels) = (*sample_rate, *channels);
    let bad = |what: &str| format!("{name}: {what}");
    if !RATES.contains(&rate) || !(1..=MAX_CHANNELS).contains(&channels) {
        return Err(bad("the sample rate or channel count is out of range"));
    }
    let plain = |caps: gst::Caps| Stream { caps, adts: false, pre_skip: 0 };
    match codec {
        Codec::Aac => {
            let (asc, adts) = match (description, first) {
                (Some(asc), _) => (asc.clone(), false),
                (None, Some(frame)) => (bitstream::adts(frame).ok_or_else(|| bad("without a description the chunks are ADTS frames"))?.asc, true),
                (None, None) => {
                    let object = bitstream::aac_object(name).ok_or_else(|| bad("not an AAC codec string"))?;
                    (bitstream::audio_specific_config(object, rate, channels).ok_or_else(|| bad("not an AAC sample rate"))?, true)
                }
            };
            let parsed = bitstream::aac_config(&asc).ok_or_else(|| bad("the description is not an AudioSpecificConfig"))?;
            if !AAC_OBJECTS.contains(&parsed.object) {
                return Err(bad("this AAC object type is not supported"));
            }
            if adts && parsed.object != AAC_LC {
                return Err(bad("ADTS carries AAC-LC; HE-AAC needs its AudioSpecificConfig as the description"));
            }
            let channels = if parsed.channels == 0 { channels } else { u32::from(parsed.channels) };
            let caps = gst::Caps::builder("audio/mpeg")
                .field("mpegversion", 4i32)
                .field("stream-format", "raw")
                .field("codec_data", gst::Buffer::from_slice(asc))
                .field("rate", parsed.sample_rate as i32)
                .field("channels", channels as i32)
                .build();
            Ok(Stream { caps, adts, pre_skip: 0 })
        }
        Codec::Opus => {
            let head = match description {
                Some(bytes) => Some(bitstream::opus_head(bytes).ok_or_else(|| bad("the description is not an OpusHead"))?),
                None => None,
            };
            let channels = head.map_or(channels, |h| u32::from(h.channels));
            if head.is_some_and(|h| h.family != 0) || !(1..=2).contains(&channels) {
                return Err(bad("only mono and stereo Opus are supported"));
            }
            let caps = gst::Caps::builder("audio/x-opus")
                .field("channel-mapping-family", 0i32)
                .field("channels", channels as i32)
                .field("rate", OPUS_RATE as i32)
                .build();
            Ok(Stream { caps, adts: false, pre_skip: head.map_or(0, |h| u32::from(h.pre_skip)) })
        }
        Codec::Mp3 => {
            let (rate, channels, _) = match first.and_then(bitstream::mp3_header) {
                Some(header) => header,
                None => (rate, channels, 0),
            };
            if !(1..=2).contains(&channels) {
                return Err(bad("MP3 is mono or stereo"));
            }
            Ok(plain(
                gst::Caps::builder("audio/mpeg")
                    .field("mpegversion", 1i32)
                    .field("mpegaudioversion", mpeg_audio_version(rate))
                    .field("layer", 3i32)
                    .field("rate", rate as i32)
                    .field("channels", channels as i32)
                    .field("parsed", true)
                    .build(),
            ))
        }
        Codec::Flac => {
            let bytes = description.as_ref().ok_or_else(|| bad("FLAC needs its STREAMINFO as the description"))?;
            let info = bitstream::flac_info(bytes).ok_or_else(|| bad("the description is not a FLAC STREAMINFO"))?;
            if !RATES.contains(&info.sample_rate) || !(1..=MAX_CHANNELS).contains(&info.channels) {
                return Err(bad("the STREAMINFO's sample rate or channel count is out of range"));
            }
            let headers = gst::Array::new([gst::Buffer::from_slice(*b"fLaC"), gst::Buffer::from_slice([&FLAC_LAST_STREAMINFO[..], &info.streaminfo].concat())]);
            Ok(plain(
                gst::Caps::builder("audio/x-flac")
                    .field("framed", true)
                    .field("rate", info.sample_rate as i32)
                    .field("channels", info.channels as i32)
                    .field("streamheader", headers)
                    .build(),
            ))
        }
        _ => Err(bad("not an audio codec this system decodes")),
    }
}

pub(super) fn decodes(codec: Codec, config: &Config) -> bool {
    stream(codec, config, None).is_ok_and(|s| pick(Role::Decoder, false, &s.caps, &[]).is_some())
}

fn float() -> gst::Caps {
    gst::Caps::builder("audio/x-raw").field("format", "F32LE").field("layout", "interleaved").build()
}

pub(super) fn decoder(codec: Codec, config: &Config, waker: Waker) -> Result<Box<dyn Session>, String> {
    Ok(Box::new(AudioDecoder { codec, config: config.clone(), waker, open: None, decoded: Decoded::new(0) }))
}

struct Open {
    pipe: Pipe,
    times: Times,
    adts: bool,
}

struct AudioDecoder {
    codec: Codec,
    config: Config,
    waker: Waker,
    open: Option<Open>,
    decoded: Decoded,
}

fn sound(decoded: &mut Decoded, sample: &gst::Sample) -> Option<Sound> {
    let info = gstreamer_audio::AudioInfo::from_caps(sample.caps()?).ok()?;
    let map = sample.buffer()?.map_readable().ok()?;
    let samples: Vec<f32> = map.as_slice().as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
    decoded.sound(&samples, info.rate(), info.channels())
}

impl AudioDecoder {
    fn start(&mut self, first: &[u8]) -> Result<(), String> {
        let name = self.config.codec().to_owned();
        let stream = stream(self.codec, &self.config, Some(first))?;
        let factory = pick(Role::Decoder, false, &stream.caps, &[]).ok_or_else(|| format!("{name}: no GStreamer decoder"))?;
        let decode = make(&factory)?;
        strict(&decode);
        let pipe = Pipe::new(&name, &stream.caps, &[decode, crate::media::gst::element("audioconvert")?], &float(), self.waker.clone())?;
        self.decoded = Decoded::new(stream.pre_skip);
        self.open = Some(Open { pipe, times: Times::default(), adts: stream.adts });
        Ok(())
    }

    fn drain(&mut self, out: &mut dyn FnMut(Output) -> bool) -> Result<(), String> {
        let Some(open) = &mut self.open else { return Ok(()) };
        while let Some(sample) = open.pipe.pull()? {
            if let Some(sound) = sound(&mut self.decoded, &sample)
                && !out(Output::Sound(sound))
            {
                return Ok(());
            }
        }
        Ok(())
    }
}

impl Session for AudioDecoder {
    fn push(&mut self, input: Input, out: &mut dyn FnMut(Output) -> bool) -> Result<(), String> {
        let Input::Chunk(Chunk { data, timestamp, duration, .. }) = input else { return Err("an audio decoder takes encoded chunks".into()) };
        if self.open.is_none() {
            self.start(&data)?;
        }
        let name = self.config.codec();
        let open = self.open.as_mut().expect("an open decoder");
        let data = if open.adts {
            let frame = bitstream::adts(&data).ok_or_else(|| format!("{name}: a chunk is not an ADTS frame"))?;
            data[frame.header..frame.length].to_vec()
        } else {
            data
        };
        let mut buffer = gst::Buffer::from_slice(data);
        open.times.mark(buffer.get_mut().expect("a new buffer"), timestamp, duration);
        self.decoded.chunk(timestamp);
        open.pipe.push(buffer)?;
        self.drain(out)
    }

    fn poll(&mut self, out: &mut dyn FnMut(Output) -> bool) -> Result<(), String> {
        self.drain(out)
    }

    fn flush(&mut self, out: &mut dyn FnMut(Output) -> bool) -> Result<(), String> {
        let Self { open, decoded, .. } = self;
        let Some(open) = open else { return Ok(()) };
        let finished = open.pipe.finish(&mut |sample| Ok(sound(decoded, &sample).is_none_or(|s| out(Output::Sound(s)))));
        open.times.clear();
        decoded.reset();
        finished
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Aac { adts: bool },
    Opus { duration: &'static str, frames: u32 },
}

struct Setup {
    kind: Kind,
    factory: gst::ElementFactory,
    output: gst::Caps,
    rate: u32,
    channels: u32,
    bitrate: Option<u64>,
    output_rate: u32,
}

fn setup(codec: Codec, config: &Config) -> Option<Setup> {
    let Config::AudioEncoder { codec: name, sample_rate, channels, bitrate, adts, frame_duration } = config else { return None };
    let (rate, channels, bitrate) = (*sample_rate, *channels, *bitrate);
    if !RATES.contains(&rate) || !(1..=MAX_ENCODED_CHANNELS).contains(&channels) {
        return None;
    }
    let (kind, output, wanted, output_rate): (Kind, gst::Caps, &[&str], u32) = match codec {
        Codec::Aac if bitstream::aac_object(name) == Some(AAC_LC) => {
            bitstream::audio_specific_config(AAC_LC, rate, channels)?;
            let caps = gst::Caps::builder("audio/mpeg").field("mpegversion", 4i32).field("stream-format", "raw").build();
            (Kind::Aac { adts: *adts }, caps, &AAC_ENCODERS, rate)
        }
        Codec::Opus => {
            let wanted = frame_duration.unwrap_or(OPUS_DEFAULT_DURATION);
            let (micros, duration) = OPUS_DURATIONS.iter().find(|(d, _)| *d == wanted)?;
            let frames = OPUS_RATE / 1000 * micros / 1000;
            (Kind::Opus { duration, frames }, gst::Caps::builder("audio/x-opus").build(), &OPUS_ENCODERS, OPUS_RATE)
        }
        _ => return None,
    };
    let factory = pick(Role::Encoder, false, &output, wanted)?;
    Some(Setup { kind, factory, output, rate, channels, bitrate, output_rate })
}

pub(super) fn encodes(codec: Codec, config: &Config) -> bool {
    setup(codec, config).is_some()
}

fn configure(setup: &Setup, encoder: &gst::Element) {
    match setup.kind {
        Kind::Opus { duration, .. } => {
            encoder.set_property_from_str("frame-size", duration);
            encoder.set_property_from_str("bitrate-type", "vbr");
            if let Some(bitrate) = setup.bitrate {
                encoder.set_property("bitrate", bitrate.clamp(*OPUS_BITRATES.start(), *OPUS_BITRATES.end()) as i32);
            }
        }
        Kind::Aac { .. } => {
            if let Some(bitrate) = setup.bitrate {
                encoder.set_property("bitrate", bitrate.min(i32::MAX as u64) as i32);
            }
        }
    }
}

pub(super) fn encoder(codec: Codec, config: &Config, waker: Waker) -> Result<Box<dyn Session>, String> {
    let name = config.codec().to_owned();
    let setup = setup(codec, config).ok_or_else(|| format!("{name}: no GStreamer encoder"))?;
    let input = gst::Caps::builder("audio/x-raw")
        .field("format", "F32LE")
        .field("layout", "interleaved")
        .field("rate", setup.rate as i32)
        .field("channels", setup.channels as i32)
        .build();
    let resampled = gst::Caps::builder("audio/x-raw").field("rate", setup.output_rate as i32).field("channels", setup.channels as i32).build();
    let filter = crate::media::gst::element("capsfilter")?;
    filter.set_property("caps", &resampled);
    let encode = make(&setup.factory)?;
    configure(&setup, &encode);
    let middle = [crate::media::gst::element("audioconvert")?, crate::media::gst::element("audioresample")?, filter, encode.clone()];
    let pipe = Pipe::new(&name, &input, &middle, &setup.output, waker)?;
    let packets = Packets { name, setup, clock: None, asc: None, pre_skip: None, described: false, emitted: 0, ending: None, encoder: encode.clone() };
    Ok(Box::new(AudioEncoder { pipe, times: Times::default(), packets, consumed: 0, end: None }))
}

struct Packets {
    name: String,
    setup: Setup,
    clock: Option<Clock>,
    asc: Option<Vec<u8>>,
    pre_skip: Option<u16>,
    described: bool,
    emitted: u64,
    ending: Option<u64>,
    encoder: gst::Element,
}

fn codec_data(caps: &gst::CapsRef) -> Option<Vec<u8>> {
    let buffer = caps.structure(0)?.get::<gst::Buffer>("codec_data").ok()?;
    Some(buffer.map_readable().ok()?.as_slice().to_vec())
}

fn canonical_asc(given: &[u8], rate: u32, channels: u32) -> Option<Vec<u8>> {
    let parsed = bitstream::aac_config(given)?;
    (parsed.object == AAC_LC && parsed.sample_rate == rate && u32::from(parsed.channels) == channels)
        .then(|| bitstream::audio_specific_config(AAC_LC, rate, channels))
        .flatten()
}

fn opus_pre_skip(caps: &gst::CapsRef) -> Option<u16> {
    let headers = caps.structure(0)?.get::<gst::ArrayRef>("streamheader").ok()?;
    let head = headers.first()?.get::<gst::Buffer>().ok()?;
    let map = head.map_readable().ok()?;
    Some(bitstream::opus_head(map.as_slice())?.pre_skip)
}

impl Packets {
    fn priming(&self, first: &gst::BufferRef) -> u32 {
        let clipped = first.meta::<gstreamer_audio::AudioClippingMeta>().and_then(|m| match m.start() {
            gst::GenericFormattedValue::Default(Some(frames)) => Some(*frames as u32),
            _ => None,
        });
        let lookahead = self.encoder.dynamic_cast_ref::<gstreamer_audio::AudioEncoder>().map_or(0, |e| e.lookahead().max(0) as u32);
        let factory = self.encoder.factory().map(|f| f.name().to_string()).unwrap_or_default();
        let known = KNOWN_DELAYS.iter().find(|(name, _)| *name == factory).map(|(_, frames)| *frames);
        clipped.filter(|&f| f > 0).or((lookahead > 0).then_some(lookahead)).or(known).unwrap_or(0)
    }

    fn encoded(&mut self, sample: &gst::Sample) -> Result<Option<Encoded>, String> {
        let Some(buffer) = sample.buffer() else { return Ok(None) };
        let Ok(map) = buffer.map_readable() else { return Ok(None) };
        let packet = map.as_slice();
        if packet.is_empty() {
            return Ok(None);
        }
        let caps = sample.caps().ok_or_else(|| format!("{}: the encoder's output has no format", self.name))?;
        let first = !self.described;
        let description = if self.described {
            None
        } else {
            match self.setup.kind {
                Kind::Aac { adts } => {
                    let given = codec_data(caps).ok_or_else(|| format!("{}: the encoder gave no AudioSpecificConfig", self.name))?;
                    let asc = canonical_asc(&given, self.setup.rate, self.setup.channels)
                        .ok_or_else(|| format!("{}: the encoder's AudioSpecificConfig is not AAC-LC at {} Hz", self.name, self.setup.rate))?;
                    self.asc = Some(asc.clone());
                    (!adts).then_some(asc)
                }
                Kind::Opus { .. } => {
                    let pre_skip = opus_pre_skip(caps).ok_or_else(|| format!("{}: the encoder gave no OpusHead", self.name))?;
                    self.pre_skip = Some(pre_skip);
                    Some(bitstream::opus_head_bytes(self.setup.channels as u8, pre_skip, self.setup.rate))
                }
            }
        };
        self.described = true;
        if let (Kind::Opus { frames: packet_frames, .. }, Some(ending), Some(pre_skip)) = (self.setup.kind, self.ending, self.pre_skip)
            && self.emitted >= (ending + u64::from(pre_skip)).div_ceil(u64::from(packet_frames))
        {
            return Ok(None);
        }
        let frames = match self.setup.kind {
            Kind::Opus { .. } => bitstream::opus_samples(packet).ok_or_else(|| format!("{}: the encoder wrote a malformed packet", self.name))?,
            Kind::Aac { .. } => AAC_FRAMES,
        };
        let Some(clock) = &mut self.clock else { return Ok(None) };
        let (timestamp, next) = clock.advance(u64::from(frames));
        self.emitted += 1;
        let data = match (self.setup.kind, &self.asc) {
            (Kind::Aac { adts: true }, Some(asc)) => {
                let header = bitstream::adts_header(asc, packet.len()).ok_or_else(|| format!("{}: a packet does not fit an ADTS frame", self.name))?;
                [&header[..], packet].concat()
            }
            _ => packet.to_vec(),
        };
        Ok(Some(Encoded {
            chunk: Chunk { data, timestamp, duration: Some(next - timestamp), key: true },
            description,
            coded: None,
            priming: first.then(|| self.priming(buffer)),
        }))
    }
}

struct AudioEncoder {
    pipe: Pipe,
    times: Times,
    packets: Packets,
    consumed: u64,
    end: Option<i64>,
}

impl AudioEncoder {
    fn push_samples(&mut self, bytes: Vec<u8>, timestamp: i64, duration: Option<i64>) -> Result<(), String> {
        let mut buffer = gst::Buffer::from_slice(bytes);
        self.times.mark(buffer.get_mut().expect("a new buffer"), timestamp, duration);
        self.pipe.push(buffer)
    }

    fn pad_opus(&mut self) -> Result<(), String> {
        let Kind::Opus { .. } = self.packets.setup.kind else { return Ok(()) };
        if self.consumed == 0 {
            return Ok(());
        }
        let rate = u64::from(self.packets.setup.rate.max(1));
        let silence = (OPUS_PADDING * rate).div_ceil(u64::from(OPUS_RATE));
        self.packets.ending = Some((self.consumed * u64::from(OPUS_RATE)).div_ceil(rate));
        let bytes = vec![0u8; silence as usize * self.packets.setup.channels as usize * 4];
        let duration = i64::try_from(silence * 1_000_000 / rate).ok();
        self.push_samples(bytes, self.end.unwrap_or(0), duration)
    }

    fn drain(&mut self, out: &mut dyn FnMut(Output) -> bool) -> Result<(), String> {
        while let Some(sample) = self.pipe.pull()? {
            if let Some(encoded) = self.packets.encoded(&sample)?
                && !out(Output::Encoded(encoded))
            {
                return Ok(());
            }
        }
        Ok(())
    }
}

impl Session for AudioEncoder {
    fn push(&mut self, input: Input, out: &mut dyn FnMut(Output) -> bool) -> Result<(), String> {
        let Input::Sound(Sound { timestamp, sample_rate, channels, frames, planar }) = input else { return Err("an audio encoder takes audio".into()) };
        let (rate, expected, output_rate) = (self.packets.setup.rate, self.packets.setup.channels, self.packets.setup.output_rate);
        if sample_rate != rate || channels != expected {
            return Err(format!("{}: {sample_rate} Hz / {channels} channels for an encoder of {rate} Hz / {expected}", self.packets.name));
        }
        let frames = frames as usize;
        if planar.len() != frames * channels as usize {
            return Err(format!("{}: {} samples are not {frames} frames of {channels} channels", self.packets.name, planar.len()));
        }
        let duration = i64::try_from(frames as u128 * 1_000_000 / u128::from(sample_rate.max(1))).ok();
        self.packets.clock.get_or_insert_with(|| Clock::new(timestamp, output_rate));
        let bytes: Vec<u8> = pcm::interleaved(&planar, channels as usize, frames).iter().flat_map(|s| s.to_le_bytes()).collect();
        self.push_samples(bytes, timestamp, duration)?;
        self.consumed += frames as u64;
        self.end = duration.map(|d| timestamp.saturating_add(d));
        self.drain(out)
    }

    fn poll(&mut self, out: &mut dyn FnMut(Output) -> bool) -> Result<(), String> {
        self.drain(out)
    }

    fn flush(&mut self, out: &mut dyn FnMut(Output) -> bool) -> Result<(), String> {
        self.pad_opus()?;
        let Self { pipe, times, packets, consumed, end } = self;
        let finished = pipe.finish(&mut |sample| Ok(packets.encoded(&sample)?.is_none_or(|e| out(Output::Encoded(e)))));
        times.clear();
        packets.clock = None;
        packets.emitted = 0;
        packets.ending = None;
        *consumed = 0;
        *end = None;
        finished
    }
}
