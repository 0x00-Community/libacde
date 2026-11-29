use std::ffi::c_void;
use std::ptr::{NonNull, null_mut};

use objc2_audio_toolbox::{
    AudioConverterDispose, AudioConverterFillComplexBuffer, AudioConverterNew, AudioConverterPrimeInfo, AudioConverterRef, AudioConverterReset,
    AudioConverterSetProperty, AudioFormatGetProperty, AudioFormatGetPropertyInfo, AudioFormatInfo, kAudioConverterDecompressionMagicCookie,
    kAudioConverterPrimeInfo, kAudioFormatProperty_FormatList,
};
use objc2_core_audio_types::{
    AudioBuffer, AudioBufferList, AudioFormatListItem, AudioStreamBasicDescription, AudioStreamPacketDescription, kAudioFormatFLAC, kAudioFormatFlagIsFloat,
    kAudioFormatFlagIsPacked, kAudioFormatLinearPCM, kAudioFormatMPEG4AAC, kAudioFormatMPEGLayer3, kAudioFormatOpus,
};

use super::super::bitstream::{self, Codec};
use super::super::{Chunk, Config, Input, Output, Session, Sound};

const NO_INPUT_YET: i32 = i32::from_be_bytes(*b"more");
const OPUS_RATE: u32 = 48_000;
const AAC_LC: u8 = 2;
const AAC_OBJECTS: [u8; 3] = [AAC_LC, 5, 29];
const OUTPUT_FRAMES: usize = 8192;
const MAX_CHANNELS: u32 = 8;
const RATES: std::ops::RangeInclusive<f64> = 1.0..=768_000.0;
const FLAC_16_BIT: u32 = 1;
const FLAC_24_BIT: u32 = 3;

pub(super) struct Converter(AudioConverterRef);

impl Converter {
    pub(super) fn new(from: &AudioStreamBasicDescription, to: &AudioStreamBasicDescription) -> Result<Self, i32> {
        let mut out: AudioConverterRef = null_mut();
        let status = unsafe { AudioConverterNew(NonNull::from(from), NonNull::from(to), NonNull::from(&mut out)) };
        if status != 0 || out.is_null() {
            return Err(status);
        }
        Ok(Self(out))
    }

    pub(super) fn set(&self, property: u32, value: &[u8]) -> Result<(), i32> {
        let Some(data) = NonNull::new(value.as_ptr().cast_mut()) else { return Err(-50) };
        let status = unsafe { AudioConverterSetProperty(self.0, property, value.len() as u32, data.cast()) };
        if status == 0 { Ok(()) } else { Err(status) }
    }

    pub(super) fn reset(&self) {
        unsafe { AudioConverterReset(self.0) };
    }

    pub(super) fn raw(&self) -> AudioConverterRef {
        self.0
    }
}

impl Drop for Converter {
    fn drop(&mut self) {
        unsafe { AudioConverterDispose(self.0) };
    }
}

pub(super) fn asbd(rate: f64, format: u32, frames_per_packet: u32, channels: u32) -> AudioStreamBasicDescription {
    AudioStreamBasicDescription {
        mSampleRate: rate,
        mFormatID: format,
        mFormatFlags: 0,
        mBytesPerPacket: 0,
        mFramesPerPacket: frames_per_packet,
        mBytesPerFrame: 0,
        mChannelsPerFrame: channels,
        mBitsPerChannel: 0,
        mReserved: 0,
    }
}

pub(super) fn float_pcm(rate: f64, channels: u32) -> AudioStreamBasicDescription {
    AudioStreamBasicDescription {
        mSampleRate: rate,
        mFormatID: kAudioFormatLinearPCM,
        mFormatFlags: kAudioFormatFlagIsFloat | kAudioFormatFlagIsPacked,
        mBytesPerPacket: 4 * channels,
        mFramesPerPacket: 1,
        mBytesPerFrame: 4 * channels,
        mChannelsPerFrame: channels,
        mBitsPerChannel: 32,
        mReserved: 0,
    }
}

fn format_from_cookie(format: u32, cookie: &[u8]) -> Option<AudioStreamBasicDescription> {
    let info = AudioFormatInfo {
        mASBD: asbd(0.0, format, 0, 0),
        mMagicCookie: NonNull::new(cookie.as_ptr().cast_mut())?.cast(),
        mMagicCookieSize: cookie.len() as u32,
    };
    let specifier = (&info as *const AudioFormatInfo).cast::<c_void>();
    let specifier_size = size_of::<AudioFormatInfo>() as u32;
    let mut size = 0u32;
    let status = unsafe { AudioFormatGetPropertyInfo(kAudioFormatProperty_FormatList, specifier_size, specifier, NonNull::from(&mut size)) };
    let count = size as usize / size_of::<AudioFormatListItem>();
    if status != 0 || count == 0 {
        return None;
    }
    let mut items = vec![AudioFormatListItem { mASBD: asbd(0.0, 0, 0, 0), mChannelLayoutTag: 0 }; count];
    let status = unsafe { AudioFormatGetProperty(kAudioFormatProperty_FormatList, specifier_size, specifier, &mut size, items.as_mut_ptr().cast()) };
    (status == 0).then(|| items[0].mASBD)
}

struct Stream {
    input: AudioStreamBasicDescription,
    cookie: Option<Vec<u8>>,
    adts: bool,
    pre_skip: u32,
}

fn stream(codec: Codec, config: &Config, first: Option<&[u8]>) -> Result<Stream, String> {
    let Config::AudioDecoder { codec: name, sample_rate, channels, description } = config else { return Err("not an audio decoder".into()) };
    let (rate, channels) = (*sample_rate, *channels);
    let bad = |what: &str| format!("{name}: {what}");
    if !RATES.contains(&f64::from(rate)) || !(1..=MAX_CHANNELS).contains(&channels) {
        return Err(bad("the sample rate or channel count is out of range"));
    }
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
                return Err(bad("this AAC object type is not supported on this Mac"));
            }
            if adts && parsed.object != AAC_LC {
                return Err(bad("ADTS carries AAC-LC; HE-AAC needs its AudioSpecificConfig as the description"));
            }
            let cookie = bitstream::esds(&asc);
            let channels = if parsed.channels == 0 { channels } else { u32::from(parsed.channels) };
            let input =
                format_from_cookie(kAudioFormatMPEG4AAC, &cookie).unwrap_or_else(|| asbd(f64::from(parsed.sample_rate), kAudioFormatMPEG4AAC, 1024, channels));
            Ok(Stream { input, cookie: Some(cookie), adts, pre_skip: 0 })
        }
        Codec::Opus => {
            let head = match description {
                Some(bytes) => Some(bitstream::opus_head(bytes).ok_or_else(|| bad("the description is not an OpusHead"))?),
                None => None,
            };
            let channels = head.map_or(channels, |h| u32::from(h.channels));
            if head.is_some_and(|h| h.family != 0) || !(1..=2).contains(&channels) {
                return Err(bad("only mono and stereo Opus are supported on this Mac"));
            }
            Ok(Stream {
                input: asbd(f64::from(OPUS_RATE), kAudioFormatOpus, 0, channels),
                cookie: None,
                adts: false,
                pre_skip: head.map_or(0, |h| u32::from(h.pre_skip)),
            })
        }
        Codec::Mp3 => {
            let (rate, channels, samples) = match first.and_then(bitstream::mp3_header) {
                Some(header) => header,
                None => (rate, channels, if rate >= 32000 { 1152 } else { 576 }),
            };
            Ok(Stream { input: asbd(f64::from(rate), kAudioFormatMPEGLayer3, samples, channels), cookie: None, adts: false, pre_skip: 0 })
        }
        Codec::Flac => {
            let bytes = description.as_ref().ok_or_else(|| bad("FLAC needs its STREAMINFO as the description"))?;
            let info = bitstream::flac_info(bytes).ok_or_else(|| bad("the description is not a FLAC STREAMINFO"))?;
            let mut input = asbd(f64::from(info.sample_rate), kAudioFormatFLAC, info.max_block, info.channels);
            input.mFormatFlags = match info.bits {
                16 => FLAC_16_BIT,
                24 => FLAC_24_BIT,
                _ => return Err(bad("only 16- and 24-bit FLAC is supported on this Mac")),
            };
            Ok(Stream { input, cookie: None, adts: false, pre_skip: 0 })
        }
        _ => Err(bad("not an audio codec this Mac decodes")),
    }
}

fn converter(name: &str, stream: &Stream) -> Result<Converter, String> {
    if !RATES.contains(&stream.input.mSampleRate) || !(1..=MAX_CHANNELS).contains(&stream.input.mChannelsPerFrame) {
        return Err(format!("{name}: {} Hz with {} channels is not supported", stream.input.mSampleRate, stream.input.mChannelsPerFrame));
    }
    let output = float_pcm(stream.input.mSampleRate, stream.input.mChannelsPerFrame);
    let converter = Converter::new(&stream.input, &output).map_err(|status| format!("{name}: the system decoder does not take this stream ({status})"))?;
    let keep_every_frame = AudioConverterPrimeInfo { leadingFrames: 0, trailingFrames: 0 };
    let bytes = unsafe { std::slice::from_raw_parts((&keep_every_frame as *const AudioConverterPrimeInfo).cast::<u8>(), size_of::<AudioConverterPrimeInfo>()) };
    _ = converter.set(kAudioConverterPrimeInfo, bytes);
    if let Some(cookie) = &stream.cookie {
        converter
            .set(kAudioConverterDecompressionMagicCookie, cookie)
            .map_err(|status| format!("{name}: the system decoder refused the description ({status})"))?;
    }
    Ok(converter)
}

pub(super) fn decodes(codec: Codec, config: &Config) -> bool {
    stream(codec, config, None).and_then(|s| converter(config.codec(), &s)).is_ok()
}

pub(super) fn decoder(codec: Codec, config: &Config) -> Option<Box<dyn Session>> {
    Some(Box::new(AudioDecoder {
        codec,
        config: config.clone(),
        name: config.codec().to_owned(),
        open: None,
        feed: Box::new(Feed { next: None, given: Vec::new(), description: packet(0, 0), channels: 0, ending: false }),
        clock: None,
        skip: 0,
    }))
}

fn packet(bytes: usize, frames: u32) -> AudioStreamPacketDescription {
    AudioStreamPacketDescription { mStartOffset: 0, mVariableFramesInPacket: frames, mDataByteSize: bytes as u32 }
}

struct Feed {
    next: Option<(Vec<u8>, u32)>,
    given: Vec<u8>,
    description: AudioStreamPacketDescription,
    channels: u32,
    ending: bool,
}

unsafe extern "C-unwind" fn give_packet(
    _: AudioConverterRef,
    packets: NonNull<u32>,
    data: NonNull<AudioBufferList>,
    descriptions: *mut *mut AudioStreamPacketDescription,
    feed: *mut c_void,
) -> i32 {
    let feed = unsafe { &mut *feed.cast::<Feed>() };
    let Some((bytes, frames)) = feed.next.take() else {
        unsafe { *packets.as_ptr() = 0 };
        return if feed.ending { 0 } else { NO_INPUT_YET };
    };
    feed.given = bytes;
    feed.description = packet(feed.given.len(), frames);
    let list = unsafe { &mut *data.as_ptr() };
    list.mNumberBuffers = 1;
    list.mBuffers[0] = AudioBuffer { mNumberChannels: feed.channels, mDataByteSize: feed.given.len() as u32, mData: feed.given.as_mut_ptr().cast() };
    unsafe { *packets.as_ptr() = 1 };
    if !descriptions.is_null() {
        unsafe { *descriptions = &mut feed.description };
    }
    0
}

struct Open {
    converter: Converter,
    rate: u32,
    channels: u32,
    adts: bool,
    pre_skip: u32,
}

struct AudioDecoder {
    codec: Codec,
    config: Config,
    name: String,
    open: Option<Open>,
    feed: Box<Feed>,
    clock: Option<Clock>,
    skip: u32,
}

struct Clock {
    base: i64,
    frames: u64,
}

impl AudioDecoder {
    fn start(&mut self, first: &[u8]) -> Result<(), String> {
        let stream = stream(self.codec, &self.config, Some(first))?;
        let converter = converter(&self.name, &stream)?;
        let (rate, channels) = (stream.input.mSampleRate as u32, stream.input.mChannelsPerFrame);
        self.feed.channels = channels;
        self.skip = stream.pre_skip;
        self.open = Some(Open { converter, rate, channels, adts: stream.adts, pre_skip: stream.pre_skip });
        Ok(())
    }

    fn drain(&mut self, out: &mut dyn FnMut(Output) -> bool) -> Result<(), String> {
        let Some(open) = &self.open else { return Ok(()) };
        let channels = open.channels as usize;
        let mut pcm: Vec<f32> = Vec::new();
        loop {
            let start = pcm.len();
            pcm.resize(start + OUTPUT_FRAMES * channels, 0.0);
            let mut list = AudioBufferList {
                mNumberBuffers: 1,
                mBuffers: [AudioBuffer {
                    mNumberChannels: open.channels,
                    mDataByteSize: (OUTPUT_FRAMES * channels * 4) as u32,
                    mData: pcm[start..].as_mut_ptr().cast(),
                }],
            };
            let mut frames = OUTPUT_FRAMES as u32;
            let feed = (&mut *self.feed as *mut Feed).cast::<c_void>();
            let status = unsafe {
                AudioConverterFillComplexBuffer(open.converter.raw(), Some(give_packet), feed, NonNull::from(&mut frames), NonNull::from(&mut list), null_mut())
            };
            pcm.truncate(start + frames as usize * channels);
            if status != 0 && status != NO_INPUT_YET {
                return Err(format!("{}: the system decoder failed ({status})", self.name));
            }
            if status == NO_INPUT_YET || frames == 0 {
                break;
            }
        }
        self.emit(pcm, out);
        Ok(())
    }

    fn emit(&mut self, mut pcm: Vec<f32>, out: &mut dyn FnMut(Output) -> bool) {
        let Some(open) = &self.open else { return };
        let channels = open.channels as usize;
        let total = pcm.len() / channels;
        if total == 0 {
            return;
        }
        let Some(clock) = &mut self.clock else { return };
        let dropped = (self.skip as usize).min(total);
        self.skip -= dropped as u32;
        clock.frames += dropped as u64;
        let offset = i128::from(clock.frames) * 1_000_000 / i128::from(open.rate.max(1));
        let timestamp = clock.base.saturating_add(i64::try_from(offset).unwrap_or(i64::MAX));
        clock.frames += (total - dropped) as u64;
        pcm.drain(..dropped * channels);
        let frames = total - dropped;
        if frames == 0 {
            return;
        }
        let mut planar = vec![0f32; pcm.len()];
        for (i, frame) in pcm.chunks_exact(channels).enumerate() {
            for (c, sample) in frame.iter().enumerate() {
                planar[c * frames + i] = *sample;
            }
        }
        out(Output::Sound(Sound { timestamp, sample_rate: open.rate, channels: open.channels, frames: frames as u32, planar }));
    }
}

impl Session for AudioDecoder {
    fn push(&mut self, input: Input, out: &mut dyn FnMut(Output) -> bool) -> Result<(), String> {
        let Input::Chunk(Chunk { data, timestamp, .. }) = input else { return Err("an audio decoder takes encoded chunks".into()) };
        if self.open.is_none() {
            self.start(&data)?;
        }
        let open = self.open.as_ref().expect("an open decoder");
        let data = if open.adts {
            let frame = bitstream::adts(&data).ok_or_else(|| format!("{}: a chunk is not an ADTS frame", self.name))?;
            data[frame.header..frame.length].to_vec()
        } else {
            data
        };
        let frames =
            if self.codec == Codec::Opus { bitstream::opus_samples(&data).ok_or_else(|| format!("{}: a chunk is not an Opus packet", self.name))? } else { 0 };
        self.feed.next = Some((data, frames));
        self.clock.get_or_insert(Clock { base: timestamp, frames: 0 });
        self.drain(out)
    }

    fn flush(&mut self, out: &mut dyn FnMut(Output) -> bool) -> Result<(), String> {
        self.feed.ending = true;
        let drained = self.drain(out);
        self.feed.ending = false;
        self.clock = None;
        if let Some(open) = &self.open {
            open.converter.reset();
            self.skip = open.pre_skip;
        }
        drained
    }
}
