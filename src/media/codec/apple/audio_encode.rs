use std::ffi::c_void;
use std::ptr::{NonNull, null_mut};

use objc2_audio_toolbox::{
    AudioConverterFillComplexBuffer, AudioConverterGetProperty, AudioConverterGetPropertyInfo, AudioConverterPrimeInfo, AudioConverterRef,
    kAudioConverterApplicableEncodeBitRates, kAudioConverterCompressionMagicCookie, kAudioConverterEncodeBitRate, kAudioConverterPrimeInfo,
    kAudioConverterPropertyMaximumOutputPacketSize,
};
use objc2_core_audio_types::{AudioBuffer, AudioBufferList, AudioStreamPacketDescription, AudioValueRange, kAudioFormatMPEG4AAC, kAudioFormatOpus};

use super::super::bitstream::{self, Codec};
use super::super::{Chunk, Config, Encoded, Input, Output, Session, Sound};
use super::audio::{Converter, asbd, float_pcm};

const NO_INPUT_YET: i32 = i32::from_be_bytes(*b"more");
const AAC_FRAMES: u32 = 1024;
const AAC_LC: u8 = 2;
const OPUS_RATE: u32 = 48_000;
const OPUS_DURATIONS: [u32; 6] = [2_500, 5_000, 10_000, 20_000, 40_000, 60_000];
const OPUS_DEFAULT_DURATION: u32 = 20_000;
const PACKETS_PER_FILL: usize = 8;
const MAX_CHANNELS: u32 = 2;

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Aac { adts: bool },
    Opus,
}

struct Setup {
    kind: Kind,
    rate: u32,
    channels: u32,
    bitrate: Option<u64>,
    output_rate: u32,
    packet_frames: u32,
}

fn setup(codec: Codec, config: &Config) -> Option<Setup> {
    let Config::AudioEncoder { codec: name, sample_rate, channels, bitrate, adts, frame_duration } = config else { return None };
    let (rate, channels, bitrate) = (*sample_rate, *channels, *bitrate);
    if !(1..=MAX_CHANNELS).contains(&channels) {
        return None;
    }
    match codec {
        Codec::Aac if bitstream::aac_object(name) == Some(AAC_LC) => {
            bitstream::audio_specific_config(AAC_LC, rate, channels)?;
            Some(Setup { kind: Kind::Aac { adts: *adts }, rate, channels, bitrate, output_rate: rate, packet_frames: AAC_FRAMES })
        }
        Codec::Opus => {
            let duration = frame_duration.unwrap_or(OPUS_DEFAULT_DURATION);
            OPUS_DURATIONS.contains(&duration).then_some(())?;
            Some(Setup { kind: Kind::Opus, rate, channels, bitrate, output_rate: OPUS_RATE, packet_frames: OPUS_RATE / 1000 * duration / 1000 })
        }
        _ => None,
    }
}

pub(super) fn encodes(codec: Codec, config: &Config) -> bool {
    setup(codec, config).is_some_and(|s| AudioEncoder::open(config.codec(), s).is_ok())
}

pub(super) fn encoder(codec: Codec, config: &Config) -> Result<Box<dyn Session>, String> {
    let setup = setup(codec, config).ok_or_else(|| format!("{} is not supported on this Mac", config.codec()))?;
    Ok(Box::new(AudioEncoder::open(config.codec(), setup)?))
}

struct Feed {
    pending: Vec<f32>,
    given: Vec<f32>,
    channels: u32,
    ending: bool,
}

unsafe extern "C-unwind" fn give_samples(
    _: AudioConverterRef,
    packets: NonNull<u32>,
    data: NonNull<AudioBufferList>,
    _: *mut *mut AudioStreamPacketDescription,
    feed: *mut c_void,
) -> i32 {
    let feed = unsafe { &mut *feed.cast::<Feed>() };
    let channels = feed.channels as usize;
    if feed.pending.is_empty() {
        unsafe { *packets.as_ptr() = 0 };
        return if feed.ending { 0 } else { NO_INPUT_YET };
    }
    feed.given = std::mem::take(&mut feed.pending);
    let frames = feed.given.len() / channels;
    let list = unsafe { &mut *data.as_ptr() };
    list.mNumberBuffers = 1;
    list.mBuffers[0] = AudioBuffer { mNumberChannels: feed.channels, mDataByteSize: (feed.given.len() * 4) as u32, mData: feed.given.as_mut_ptr().cast() };
    unsafe { *packets.as_ptr() = frames as u32 };
    0
}

struct AudioEncoder {
    name: String,
    setup: Setup,
    converter: Converter,
    feed: Box<Feed>,
    packet_size: usize,
    asc: Vec<u8>,
    description: Option<Vec<u8>>,
    described: bool,
    clock: Option<(i64, u64)>,
}

fn property<T: Copy>(converter: &Converter, id: u32, mut value: T) -> Option<T> {
    let mut size = size_of::<T>() as u32;
    let status = unsafe { AudioConverterGetProperty(converter.raw(), id, NonNull::from(&mut size), NonNull::from(&mut value).cast()) };
    (status == 0).then_some(value)
}

fn bytes_property(converter: &Converter, id: u32) -> Option<Vec<u8>> {
    let mut size = 0u32;
    if unsafe { AudioConverterGetPropertyInfo(converter.raw(), id, &mut size, null_mut()) } != 0 || size == 0 {
        return None;
    }
    let mut bytes = vec![0u8; size as usize];
    let status = unsafe { AudioConverterGetProperty(converter.raw(), id, NonNull::from(&mut size), NonNull::new(bytes.as_mut_ptr())?.cast()) };
    bytes.truncate(size as usize);
    (status == 0).then_some(bytes)
}

fn nearest_bitrate(converter: &Converter, wanted: u64) -> Option<u32> {
    let mut size = 0u32;
    if unsafe { AudioConverterGetPropertyInfo(converter.raw(), kAudioConverterApplicableEncodeBitRates, &mut size, null_mut()) } != 0 {
        return None;
    }
    let mut ranges = vec![AudioValueRange { mMinimum: 0.0, mMaximum: 0.0 }; size as usize / size_of::<AudioValueRange>()];
    let status = unsafe {
        AudioConverterGetProperty(converter.raw(), kAudioConverterApplicableEncodeBitRates, NonNull::from(&mut size), NonNull::new(ranges.as_mut_ptr())?.cast())
    };
    if status != 0 {
        return None;
    }
    let wanted = wanted as f64;
    ranges.iter().map(|r| wanted.clamp(r.mMinimum, r.mMaximum)).min_by(|a, b| (a - wanted).abs().total_cmp(&(b - wanted).abs())).map(|rate| rate.round() as u32)
}

impl AudioEncoder {
    fn open(name: &str, setup: Setup) -> Result<Self, String> {
        let input = float_pcm(f64::from(setup.rate), setup.channels);
        let format = if setup.kind == Kind::Opus { kAudioFormatOpus } else { kAudioFormatMPEG4AAC };
        let output = asbd(f64::from(setup.output_rate), format, setup.packet_frames, setup.channels);
        let converter = Converter::new(&input, &output).map_err(|status| format!("{name}: the system encoder does not take this format ({status})"))?;
        if let Some(wanted) = setup.bitrate {
            let rate = nearest_bitrate(&converter, wanted).ok_or_else(|| format!("{name}: the system encoder has no bitrates"))?;
            converter
                .set(kAudioConverterEncodeBitRate, &rate.to_ne_bytes())
                .map_err(|status| format!("{name}: the system encoder refused {rate} b/s ({status})"))?;
        }
        let packet_size = property(&converter, kAudioConverterPropertyMaximumOutputPacketSize, 0u32).filter(|&s| s > 0).unwrap_or(6144) as usize;
        let (asc, description) = match setup.kind {
            Kind::Aac { adts } => {
                let cookie = bytes_property(&converter, kAudioConverterCompressionMagicCookie)
                    .ok_or_else(|| format!("{name}: the system encoder has no configuration"))?;
                let asc = bitstream::esds_asc(&cookie).ok_or_else(|| format!("{name}: the system encoder's configuration is not an esds"))?;
                let description = (!adts).then(|| asc.clone());
                (asc, description)
            }
            Kind::Opus => {
                let prime = property(&converter, kAudioConverterPrimeInfo, AudioConverterPrimeInfo { leadingFrames: 0, trailingFrames: 0 });
                let pre_skip = prime.map_or(0, |p| p.leadingFrames).min(u32::from(u16::MAX)) as u16;
                (Vec::new(), Some(bitstream::opus_head_bytes(setup.channels as u8, pre_skip, setup.rate)))
            }
        };
        let channels = setup.channels;
        Ok(Self {
            name: name.to_owned(),
            setup,
            converter,
            feed: Box::new(Feed { pending: Vec::new(), given: Vec::new(), channels, ending: false }),
            packet_size,
            asc,
            description,
            described: false,
            clock: None,
        })
    }

    fn drain(&mut self, out: &mut dyn FnMut(Output) -> bool) -> Result<(), String> {
        loop {
            let mut bytes = vec![0u8; self.packet_size * PACKETS_PER_FILL];
            let mut descriptions = vec![AudioStreamPacketDescription { mStartOffset: 0, mVariableFramesInPacket: 0, mDataByteSize: 0 }; PACKETS_PER_FILL];
            let mut list = AudioBufferList {
                mNumberBuffers: 1,
                mBuffers: [AudioBuffer { mNumberChannels: self.setup.channels, mDataByteSize: bytes.len() as u32, mData: bytes.as_mut_ptr().cast() }],
            };
            let mut packets = PACKETS_PER_FILL as u32;
            let feed = (&mut *self.feed as *mut Feed).cast::<c_void>();
            let status = unsafe {
                AudioConverterFillComplexBuffer(
                    self.converter.raw(),
                    Some(give_samples),
                    feed,
                    NonNull::from(&mut packets),
                    NonNull::from(&mut list),
                    descriptions.as_mut_ptr(),
                )
            };
            if status != 0 && status != NO_INPUT_YET {
                return Err(format!("{}: the system encoder failed ({status})", self.name));
            }
            for description in &descriptions[..packets as usize] {
                let start = description.mStartOffset as usize;
                let Some(packet) = bytes.get(start..start + description.mDataByteSize as usize) else {
                    return Err(format!("{}: the system encoder wrote past its buffer", self.name));
                };
                if !self.emit(packet, out)? {
                    return Ok(());
                }
            }
            if status == NO_INPUT_YET || packets == 0 {
                return Ok(());
            }
        }
    }

    fn emit(&mut self, packet: &[u8], out: &mut dyn FnMut(Output) -> bool) -> Result<bool, String> {
        let frames_here = match self.setup.kind {
            Kind::Opus => bitstream::opus_samples(packet).unwrap_or(self.setup.packet_frames),
            Kind::Aac { .. } => AAC_FRAMES,
        };
        let rate = i128::from(self.setup.output_rate);
        let (base, frames) = self.clock.get_or_insert((0, 0));
        let at = |frames: u64| base.saturating_add(i64::try_from(i128::from(frames) * 1_000_000 / rate).unwrap_or(i64::MAX));
        let (timestamp, next) = (at(*frames), at(*frames + u64::from(frames_here)));
        *frames += u64::from(frames_here);
        let data = match self.setup.kind {
            Kind::Aac { adts: true } => {
                let header = bitstream::adts_header(&self.asc, packet.len()).ok_or_else(|| format!("{}: a packet does not fit an ADTS frame", self.name))?;
                [&header[..], packet].concat()
            }
            _ => packet.to_vec(),
        };
        let first = !self.described;
        self.described = true;
        let encoded = Encoded {
            chunk: Chunk { data, timestamp, duration: Some(next - timestamp), key: true },
            description: if first { self.description.clone() } else { None },
            coded: None,
        };
        Ok(out(Output::Encoded(encoded)))
    }
}

impl Session for AudioEncoder {
    fn push(&mut self, input: Input, out: &mut dyn FnMut(Output) -> bool) -> Result<(), String> {
        let Input::Sound(Sound { timestamp, sample_rate, channels, frames, planar }) = input else { return Err("an audio encoder takes audio".into()) };
        if sample_rate != self.setup.rate || channels != self.setup.channels {
            return Err(format!("{}: {sample_rate} Hz / {channels} channels for an encoder of {} Hz / {}", self.name, self.setup.rate, self.setup.channels));
        }
        let frames = frames as usize;
        if planar.len() != frames * channels as usize {
            return Err(format!("{}: {} samples are not {frames} frames of {channels} channels", self.name, planar.len()));
        }
        self.clock.get_or_insert((timestamp, 0));
        self.feed.pending.reserve(planar.len());
        for i in 0..frames {
            for c in 0..channels as usize {
                self.feed.pending.push(planar[c * frames + i]);
            }
        }
        self.drain(out)
    }

    fn flush(&mut self, out: &mut dyn FnMut(Output) -> bool) -> Result<(), String> {
        self.feed.ending = true;
        let drained = self.drain(out);
        self.feed.ending = false;
        self.feed.pending.clear();
        self.converter.reset();
        self.clock = None;
        drained
    }
}
