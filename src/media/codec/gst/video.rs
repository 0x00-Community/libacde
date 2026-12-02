use gstreamer as gst;
use gstreamer::prelude::*;

use super::super::bitstream::{self, Codec};
use super::super::{Chunk, Config, Encoded, Input, Output, Picture, Session, Waker};
use super::{Pipe, Role, Times, make, pick, strict, yuv};

const MAX_SIDE: u32 = 8192;
const VP9_PROFILE_0: u8 = 0;
const EIGHT_BITS: u8 = 8;
const H264_BASELINE: u8 = 0x42;
const H264_MAIN: u8 = 0x4d;
const H264_HIGH: u8 = 0x64;
const VPX_ENCODERS: [&str; 2] = ["vp8enc", "vp9enc"];
const H264_ENCODERS: [&str; 1] = ["x264enc"];
const KEY_FRAME_INTERVAL_FRAMES: u32 = 7200;
const VPX_REALTIME: i64 = 1;
const VPX_SPEED: i32 = 4;
const VPX_REALTIME_SPEED: i32 = 8;
const MAX_THREADS: usize = 8;
const VP9_BT_601: u8 = 1;
const VP9_BT_709: u8 = 2;
const VP9_SMPTE_170: u8 = 3;
const VP9_SMPTE_240: u8 = 4;
const VP9_BT_2020: u8 = 5;

fn threads() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get()).min(MAX_THREADS)
}

fn decoder_caps(codec: Codec, config: &Config) -> Option<gst::Caps> {
    let Config::VideoDecoder { codec: name, description, coded, .. } = config else { return None };
    let record = |builder: gst::caps::Builder<gst::caps::NoFeature>| match description {
        Some(bytes) => builder.field("codec_data", gst::Buffer::from_slice(bytes.clone())),
        None => builder,
    };
    let builder = match codec {
        Codec::Vp8 => gst::Caps::builder("video/x-vp8"),
        Codec::Vp9 => {
            let profile = bitstream::vp9_profile(name)?;
            gst::Caps::builder("video/x-vp9").field("profile", profile.profile.to_string())
        }
        Codec::H264 => {
            let format = if description.is_some() { "avc" } else { "byte-stream" };
            record(gst::Caps::builder("video/x-h264").field("stream-format", format).field("alignment", "au"))
        }
        Codec::Hevc => {
            let format = if description.is_some() { "hvc1" } else { "byte-stream" };
            record(gst::Caps::builder("video/x-h265").field("stream-format", format).field("alignment", "au"))
        }
        Codec::Av1 => record(gst::Caps::builder("video/x-av1").field("stream-format", "obu-stream").field("alignment", "tu")),
        _ => return None,
    };
    let builder = match coded {
        Some((width, height)) if (1..=MAX_SIDE).contains(width) && (1..=MAX_SIDE).contains(height) => {
            builder.field("width", *width as i32).field("height", *height as i32)
        }
        Some(_) => return None,
        None => builder,
    };
    Some(builder.build())
}

fn parser_name(codec: Codec) -> Option<&'static str> {
    match codec {
        Codec::H264 => Some("h264parse"),
        Codec::Hevc => Some("h265parse"),
        Codec::Av1 => Some("av1parse"),
        _ => None,
    }
}

fn parser(codec: Codec) -> Option<gst::Element> {
    gst::ElementFactory::make(parser_name(codec)?).build().ok()
}

fn parsed_caps(codec: Codec, name: &str) -> Option<gst::Caps> {
    let profile = match codec {
        Codec::H264 => match bitstream::avc_profile_level(name)?.0 {
            66 => Some("baseline"),
            77 => Some("main"),
            88 => Some("extended"),
            100 => Some("high"),
            110 => Some("high-10"),
            122 => Some("high-4:2:2"),
            244 => Some("high-4:4:4"),
            _ => None,
        },
        Codec::Hevc => match bitstream::hevc_profile(name)? {
            1 => Some("main"),
            2 => Some("main-10"),
            3 => Some("main-still-picture"),
            _ => None,
        },
        _ => None,
    };
    let family = match codec {
        Codec::H264 => "video/x-h264",
        Codec::Hevc => "video/x-h265",
        Codec::Av1 => "video/x-av1",
        _ => return None,
    };
    let builder = gst::Caps::builder(family);
    Some(match profile {
        Some(profile) => builder.field("profile", profile).build(),
        None => builder.build(),
    })
}

fn decoder_factory(codec: Codec, config: &Config, caps: &gst::Caps) -> Option<gst::ElementFactory> {
    if parser_name(codec).and_then(gst::ElementFactory::find).is_some() {
        pick(Role::ParsedDecoder, true, &parsed_caps(codec, config.codec())?, &[])
    } else {
        pick(Role::Decoder, true, caps, &[])
    }
}

fn filled(caps: &gst::CapsRef) -> Option<gst::Caps> {
    use gstreamer_video::{VideoColorMatrix, VideoColorPrimaries, VideoColorRange, VideoColorimetry, VideoTransferFunction};
    let given: Option<VideoColorimetry> = caps.structure(0)?.get::<&str>("colorimetry").ok().and_then(|c| c.parse().ok());
    let bt709: VideoColorimetry = "bt709".parse().ok()?;
    let colorimetry = match given {
        Some(c)
            if c.matrix() != VideoColorMatrix::Unknown
                && c.transfer() != VideoTransferFunction::Unknown
                && c.primaries() != VideoColorPrimaries::Unknown
                && c.range() != VideoColorRange::Unknown =>
        {
            return None;
        }
        Some(c) => VideoColorimetry::new(
            if c.range() == VideoColorRange::Unknown { bt709.range() } else { c.range() },
            if c.matrix() == VideoColorMatrix::Unknown { bt709.matrix() } else { c.matrix() },
            if c.transfer() == VideoTransferFunction::Unknown { bt709.transfer() } else { c.transfer() },
            if c.primaries() == VideoColorPrimaries::Unknown { bt709.primaries() } else { c.primaries() },
        ),
        None => bt709,
    };
    let mut caps = caps.to_owned();
    caps.make_mut().set("colorimetry", colorimetry.to_string());
    Some(caps)
}

fn untagged_as_bt709(parser: &gst::Element) {
    let Some(pad) = parser.static_pad("src") else { return };
    pad.add_probe(gst::PadProbeType::EVENT_DOWNSTREAM, |_, info| {
        if let Some(gst::PadProbeData::Event(event)) = &info.data
            && let gst::EventView::Caps(given) = event.view()
            && let Some(caps) = filled(given.caps())
        {
            info.data = Some(gst::PadProbeData::Event(gst::event::Caps::new(&caps)));
        }
        gst::PadProbeReturn::Ok
    });
}

pub(super) fn decodes(codec: Codec, config: &Config) -> bool {
    decoder_caps(codec, config).is_some_and(|caps| decoder_factory(codec, config, &caps).is_some())
}

fn convert() -> Result<gst::Element, String> {
    let convert = crate::media::gst::element("videoconvert")?;
    convert.set_property("n-threads", threads() as u32);
    Ok(convert)
}

pub(super) fn decoder(codec: Codec, config: &Config, waker: Waker) -> Result<Box<dyn Session>, String> {
    let name = config.codec().to_owned();
    let caps = decoder_caps(codec, config).ok_or_else(|| format!("{name}: not a video codec this system decodes"))?;
    let factory = decoder_factory(codec, config, &caps).ok_or_else(|| format!("{name}: no GStreamer decoder"))?;
    let decode = make(&factory)?;
    strict(&decode);
    if let Config::VideoDecoder { realtime: true, .. } = config {
        if decode.find_property("thread-type").is_some() {
            decode.set_property_from_str("thread-type", "slice");
        }
        if decode.find_property("max-display-delay").is_some() {
            decode.set_property("max-display-delay", 0i32);
        }
    }
    let parser = parser(codec);
    let mut caps = caps;
    match (codec, &parser) {
        (Codec::H264 | Codec::Hevc, Some(parser)) => untagged_as_bt709(parser),
        (Codec::H264 | Codec::Hevc | Codec::Vp8, _) => caps.make_mut().set("colorimetry", "bt709"),
        _ => {}
    }
    let mut middle: Vec<gst::Element> = parser.into_iter().collect();
    middle.extend([decode, convert()?]);
    let pipe = Pipe::new(&name, &caps, &middle, &yuv::caps(), waker)?;
    let nal_length = match (codec, description(config)) {
        (Codec::H264, Some(record)) => Some(bitstream::avcc_parameter_sets(record).map_or(4, |(_, size)| size)),
        (Codec::Hevc, Some(record)) => Some(bitstream::hvcc_parameter_sets(record).map_or(4, |(_, size)| size)),
        _ => None,
    };
    Ok(Box::new(VideoDecoder { pipe, times: Times::default(), name, codec, caps, colour: None, nal_length, starting: true }))
}

struct VideoDecoder {
    pipe: Pipe,
    times: Times,
    name: String,
    codec: Codec,
    caps: gst::Caps,
    colour: Option<String>,
    nal_length: Option<usize>,
    starting: bool,
}

fn description(config: &Config) -> Option<&Vec<u8>> {
    let Config::VideoDecoder { description, .. } = config else { return None };
    description.as_ref()
}

fn starts_cleanly(codec: Codec, data: &[u8], nal_length: Option<usize>) -> bool {
    const VP8_INTER: u8 = 1;
    match codec {
        Codec::H264 | Codec::Hevc => {
            let units = match nal_length {
                Some(size) => bitstream::prefixed_units(data, size).unwrap_or_default(),
                None => bitstream::annexb_units(data),
            };
            bitstream::is_key_frame(codec, &bitstream::length_prefixed(&units))
        }
        Codec::Vp9 => bitstream::vp9_key_frame(data).is_some(),
        Codec::Vp8 => data.first().is_some_and(|b| b & VP8_INTER == 0),
        _ => true,
    }
}

fn vp9_colorimetry(frame: &[u8]) -> Option<Option<String>> {
    let key = bitstream::vp9_key_frame(frame)?;
    let name = match key.color_space {
        VP9_BT_601 | VP9_SMPTE_170 => "bt601",
        VP9_BT_709 => "bt709",
        VP9_SMPTE_240 => "smpte240m",
        VP9_BT_2020 => "bt2020",
        _ => return Some(None),
    };
    let standard: gstreamer_video::VideoColorimetry = name.parse().ok()?;
    let range = if key.full_range { gstreamer_video::VideoColorRange::Range0_255 } else { gstreamer_video::VideoColorRange::Range16_235 };
    Some(Some(gstreamer_video::VideoColorimetry::new(range, standard.matrix(), standard.transfer(), standard.primaries()).to_string()))
}

fn picture(times: &mut Times, sample: &gst::Sample) -> Option<Picture> {
    let (timestamp, duration) = times.take(sample.buffer()?.pts())?;
    let (width, height, rgba) = yuv::rgba(sample)?;
    Some(Picture { width, height, rgba, timestamp, duration, key: false })
}

impl VideoDecoder {
    fn drain(&mut self, out: &mut dyn FnMut(Output) -> bool) -> Result<(), String> {
        while let Some(sample) = self.pipe.pull()? {
            if let Some(picture) = picture(&mut self.times, &sample)
                && !out(Output::Picture(picture))
            {
                return Ok(());
            }
        }
        Ok(())
    }
}

impl Session for VideoDecoder {
    fn push(&mut self, input: Input, out: &mut dyn FnMut(Output) -> bool) -> Result<(), String> {
        let Input::Chunk(Chunk { data, timestamp, duration, key }) = input else { return Err("a video decoder takes encoded chunks".into()) };
        if self.starting && !starts_cleanly(self.codec, &data, self.nal_length) {
            return Err(format!("{}: the first chunk is not a key frame", self.name));
        }
        self.starting = false;
        if self.codec == Codec::Vp9
            && key
            && let Some(colour) = vp9_colorimetry(&data)
            && colour != self.colour
        {
            let mut caps = self.caps.clone();
            if let Some(colour) = &colour {
                caps.make_mut().set("colorimetry", colour);
            }
            self.colour = colour;
            self.pipe.set_caps(&caps);
        }
        let mut buffer = gst::Buffer::from_slice(data);
        {
            let buffer = buffer.get_mut().expect("a new buffer");
            self.times.stamp(buffer, timestamp, duration);
            if !key {
                buffer.set_flags(gst::BufferFlags::DELTA_UNIT);
            }
        }
        self.pipe.push(buffer)?;
        self.drain(out)
    }

    fn poll(&mut self, out: &mut dyn FnMut(Output) -> bool) -> Result<(), String> {
        self.drain(out)
    }

    fn flush(&mut self, out: &mut dyn FnMut(Output) -> bool) -> Result<(), String> {
        self.starting = true;
        let Self { pipe, times, .. } = self;
        let finished = pipe.finish(&mut |sample| Ok(picture(times, &sample).is_none_or(|p| out(Output::Picture(p)))));
        times.clear();
        finished
    }
}

struct Setup {
    codec: Codec,
    factory: gst::ElementFactory,
    output: gst::Caps,
    width: u32,
    height: u32,
    bitrate: Option<u64>,
    constant: bool,
    framerate: Option<f64>,
    realtime: bool,
    annexb: bool,
}

fn h264_profile(profile: u8) -> Option<&'static str> {
    match profile {
        H264_BASELINE => Some("constrained-baseline"),
        H264_MAIN => Some("main"),
        H264_HIGH => Some("high"),
        _ => None,
    }
}

fn setup(codec: Codec, config: &Config) -> Option<Setup> {
    let Config::VideoEncoder { codec: name, width, height, bitrate, constant, framerate, realtime, annexb } = config else { return None };
    let (width, height) = (*width, *height);
    if !(1..=MAX_SIDE).contains(&width) || !(1..=MAX_SIDE).contains(&height) {
        return None;
    }
    let (output, wanted): (gst::Caps, &[&str]) = match codec {
        Codec::Vp8 => (gst::Caps::builder("video/x-vp8").build(), &VPX_ENCODERS),
        Codec::Vp9 => {
            let profile = bitstream::vp9_profile(name)?;
            if profile.profile != VP9_PROFILE_0 || profile.bit_depth != EIGHT_BITS {
                return None;
            }
            (gst::Caps::builder("video/x-vp9").build(), &VPX_ENCODERS)
        }
        Codec::H264 => {
            let (profile, level) = bitstream::avc_profile_level(name)?;
            if !bitstream::h264_level_fits(level, width, height) || width % 2 != 0 || height % 2 != 0 {
                return None;
            }
            let format = if *annexb { "byte-stream" } else { "avc" };
            let caps =
                gst::Caps::builder("video/x-h264").field("stream-format", format).field("alignment", "au").field("profile", h264_profile(profile)?).build();
            (caps, &H264_ENCODERS)
        }
        _ => return None,
    };
    let factory = pick(Role::Encoder, true, &output, wanted)?;
    Some(Setup { codec, factory, output, width, height, bitrate: *bitrate, constant: *constant, framerate: *framerate, realtime: *realtime, annexb: *annexb })
}

pub(super) fn encodes(codec: Codec, config: &Config) -> bool {
    setup(codec, config).is_some()
}

fn configure(setup: &Setup, encoder: &gst::Element) {
    match setup.factory.name().as_str() {
        "vp8enc" | "vp9enc" => {
            encoder.set_property("deadline", VPX_REALTIME);
            encoder.set_property("cpu-used", if setup.realtime { VPX_REALTIME_SPEED } else { VPX_SPEED });
            encoder.set_property("lag-in-frames", 0i32);
            encoder.set_property("threads", threads() as i32);
            encoder.set_property_from_str("keyframe-mode", "disabled");
            encoder.set_property_from_str("end-usage", if setup.constant { "cbr" } else { "vbr" });
            encoder.set_property("target-bitrate", setup.bitrate.map_or(0, |b| b.min(i32::MAX as u64)) as i32);
            if setup.codec == Codec::Vp9 {
                encoder.set_property("row-mt", true);
            }
        }
        "x264enc" => {
            encoder.set_property_from_str("speed-preset", if setup.realtime { "veryfast" } else { "medium" });
            encoder.set_property_from_str("tune", "zerolatency");
            encoder.set_property("bframes", 0u32);
            encoder.set_property("aud", false);
            encoder.set_property("b-adapt", false);
            encoder.set_property("key-int-max", KEY_FRAME_INTERVAL_FRAMES);
            match setup.bitrate {
                Some(bitrate) => {
                    encoder.set_property_from_str("pass", "cbr");
                    encoder.set_property("bitrate", (bitrate / 1000).clamp(1, 2_048_000) as u32);
                }
                None => encoder.set_property_from_str("pass", "qual"),
            }
        }
        _ => {}
    }
}

pub(super) fn encoder(codec: Codec, config: &Config, waker: Waker) -> Result<Box<dyn Session>, String> {
    let name = config.codec().to_owned();
    let setup = setup(codec, config).ok_or_else(|| format!("{name}: no GStreamer encoder"))?;
    let framerate = setup.framerate.filter(|f| f.is_finite() && *f > 0.0).and_then(gst::Fraction::approximate_f64).unwrap_or(gst::Fraction::new(0, 1));
    let colorimetry: gstreamer_video::VideoColorimetry = "bt709".parse().map_err(|_| format!("{name}: no colorimetry"))?;
    let info = gstreamer_video::VideoInfo::builder(gstreamer_video::VideoFormat::I420, setup.width, setup.height)
        .fps(framerate)
        .colorimetry(&colorimetry)
        .build()
        .map_err(|_| format!("{name}: no video format for {}x{}", setup.width, setup.height))?;
    let input = info.to_caps().map_err(|_| format!("{name}: no caps for {}x{}", setup.width, setup.height))?;
    let encode = make(&setup.factory)?;
    configure(&setup, &encode);
    let pipe = Pipe::new(&name, &input, &[encode], &setup.output, waker)?;
    let chunks = Chunks { size: (setup.width, setup.height), annexb: setup.annexb, description: None, described: false };
    Ok(Box::new(VideoEncoder { pipe, times: Times::default(), chunks, info }))
}

struct Chunks {
    size: (u32, u32),
    annexb: bool,
    description: Option<Vec<u8>>,
    described: bool,
}

impl Chunks {
    fn encoded(&mut self, times: &mut Times, sample: &gst::Sample) -> Option<Encoded> {
        let buffer = sample.buffer()?;
        let (timestamp, duration) = times.take(buffer.pts())?;
        let data = buffer.map_readable().ok()?.as_slice().to_vec();
        let key = !buffer.flags().contains(gst::BufferFlags::DELTA_UNIT);
        let description = if self.annexb {
            None
        } else {
            sample.caps()?.structure(0)?.get::<gst::Buffer>("codec_data").ok().and_then(|b| b.map_readable().ok().map(|m| m.as_slice().to_vec()))
        };
        let changed = !self.described || (description.is_some() && description != self.description);
        self.described = true;
        if changed {
            self.description = description;
        }
        Some(Encoded {
            chunk: Chunk { data, timestamp, duration, key },
            description: if changed { self.description.clone() } else { None },
            coded: changed.then_some(self.size),
            priming: None,
        })
    }
}

struct VideoEncoder {
    pipe: Pipe,
    times: Times,
    chunks: Chunks,
    info: gstreamer_video::VideoInfo,
}

impl VideoEncoder {
    fn drain(&mut self, out: &mut dyn FnMut(Output) -> bool) -> Result<(), String> {
        while let Some(sample) = self.pipe.pull()? {
            if let Some(encoded) = self.chunks.encoded(&mut self.times, &sample)
                && !out(Output::Encoded(encoded))
            {
                return Ok(());
            }
        }
        Ok(())
    }
}

impl Session for VideoEncoder {
    fn push(&mut self, input: Input, out: &mut dyn FnMut(Output) -> bool) -> Result<(), String> {
        let Input::Picture(picture) = input else { return Err("a video encoder takes frames".into()) };
        let (width, height) = self.chunks.size;
        if (picture.width, picture.height) != (width, height) || picture.rgba.len() != width as usize * height as usize * 4 {
            return Err(format!("{}: a {}x{} frame for a {width}x{height} encoder", self.pipe.name, picture.width, picture.height));
        }
        if picture.key {
            self.pipe.send(gstreamer_video::DownstreamForceKeyUnitEvent::builder().all_headers(true).build());
        }
        let mut buffer = yuv::i420(&picture.rgba, &self.info).ok_or_else(|| format!("{}: a frame could not be converted", self.pipe.name))?;
        self.times.stamp(buffer.get_mut().expect("a new buffer"), picture.timestamp, picture.duration);
        self.pipe.push(buffer)?;
        self.drain(out)
    }

    fn poll(&mut self, out: &mut dyn FnMut(Output) -> bool) -> Result<(), String> {
        self.drain(out)
    }

    fn flush(&mut self, out: &mut dyn FnMut(Output) -> bool) -> Result<(), String> {
        let Self { pipe, times, chunks, .. } = self;
        let finished = pipe.finish(&mut |sample| Ok(chunks.encoded(times, &sample).is_none_or(|e| out(Output::Encoded(e)))));
        times.clear();
        finished
    }
}
