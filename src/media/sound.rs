use std::io::{self, Read, Seek, SeekFrom};
use std::sync::{Arc, Mutex};

use symphonia::core::codecs::CodecParameters;
use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
use symphonia::core::errors::{Error, SeekErrorKind};
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo};
use symphonia::core::io::{MediaSource, MediaSourceStream};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::units::{Time, TimeBase, Timestamp};

use super::{Backend, CHANNELS, Frame, Info, Pcm, Pull, RATE, Ranged, SAMPLE_RATES, Source, lock};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Format {
    pub rate: f64,
    pub channels: usize,
}

struct Memory(Arc<[u8]>);

impl Ranged for Memory {
    fn size(&self) -> u64 {
        self.0.len() as u64
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        let rest = self.0.get(usize::try_from(offset).unwrap_or(usize::MAX)..).unwrap_or_default();
        let n = rest.len().min(buf.len());
        buf[..n].copy_from_slice(&rest[..n]);
        Ok(n)
    }

    fn close(&self) {}
}

struct Disk(std::fs::File);

impl Ranged for Disk {
    fn size(&self) -> u64 {
        self.0.metadata().map_or(0, |m| m.len())
    }

    #[cfg(unix)]
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        std::os::unix::fs::FileExt::read_at(&self.0, buf, offset)
    }

    #[cfg(windows)]
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        std::os::windows::fs::FileExt::seek_read(&self.0, buf, offset)
    }

    fn close(&self) {}
}

struct Cursor {
    data: Arc<dyn Ranged>,
    at: u64,
}

impl Read for Cursor {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            match self.data.read_at(self.at, buf) {
                Ok(n) => {
                    self.at += n as u64;
                    return Ok(n);
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
    }
}

impl Seek for Cursor {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let at = match to {
            SeekFrom::Start(at) => Some(at),
            SeekFrom::End(by) => self.data.size().checked_add_signed(by),
            SeekFrom::Current(by) => self.at.checked_add_signed(by),
        };
        self.at = at.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "a seek before the start"))?;
        Ok(self.at)
    }
}

impl MediaSource for Cursor {
    fn is_seekable(&self) -> bool {
        true
    }

    fn byte_len(&self) -> Option<u64> {
        Some(self.data.size())
    }
}

struct Opened {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    track: u32,
    base: Option<TimeBase>,
    rate: f64,
    channels: usize,
    frames: Option<u64>,
}

impl Opened {
    fn new(data: &Arc<dyn Ranged>) -> Result<Opened, String> {
        let source = MediaSourceStream::new(Box::new(Cursor { data: data.clone(), at: 0 }), Default::default());
        let format = symphonia::default::get_probe()
            .probe(&Hint::new(), source, FormatOptions::default(), MetadataOptions::default())
            .map_err(|e| format!("unsupported audio: {e}"))?;
        let (track, params) = format
            .tracks()
            .iter()
            .find_map(|t| match &t.codec_params {
                Some(CodecParameters::Audio(p)) => Some((t, p)),
                _ => None,
            })
            .ok_or("no audio track")?;
        let decoder = symphonia::default::get_codecs()
            .make_audio_decoder(params, &AudioDecoderOptions::default().gapless(true))
            .map_err(|e| format!("unsupported codec: {e}"))?;
        let rate = f64::from(params.sample_rate.ok_or("no sample rate")?);
        if !SAMPLE_RATES.contains(&rate) {
            return Err(format!("unsupported audio: a sample rate of {rate} Hz"));
        }
        let channels = match &params.channels {
            Some(channels) if channels.count() == 0 => return Err("unsupported audio: no channels".into()),
            Some(channels) => channels.count(),
            None => 0,
        };
        let (base, frames, track) = (track.time_base, track.num_frames, track.id);
        Ok(Opened { format, decoder, track, base, rate, channels, frames })
    }

    fn seconds(&self, ts: i64) -> f64 {
        match self.base.and_then(|b| b.calc_time(Timestamp::new(ts))) {
            Some(t) => t.as_secs_f64(),
            None => ts as f64 / self.rate,
        }
    }

    fn next(&mut self, out: &mut Vec<f32>) -> Result<Option<usize>, String> {
        loop {
            let packet = match self.format.next_packet() {
                Ok(Some(packet)) => packet,
                Ok(None) => return Ok(None),
                Err(Error::IoError(e)) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
                Err(Error::ResetRequired) => {
                    self.decoder.reset();
                    continue;
                }
                Err(e) => return Err(e.to_string()),
            };
            if packet.track_id != self.track {
                continue;
            }
            match self.decoder.decode(&packet) {
                Ok(decoded) => {
                    let channels = decoded.spec().channels().count();
                    decoded.copy_to_vec_interleaved(&mut *out);
                    if channels > 0 && !out.is_empty() {
                        return Ok(Some(channels));
                    }
                }
                Err(Error::DecodeError(_)) => continue,
                Err(Error::IoError(e)) if e.kind() == io::ErrorKind::UnexpectedEof => continue,
                Err(e) => return Err(e.to_string()),
            }
        }
    }

    fn scanned(data: &Arc<dyn Ranged>) -> Option<f64> {
        let mut o = Opened::new(data).ok()?;
        let mut total: u64 = 0;
        loop {
            match o.format.next_packet() {
                Ok(Some(packet)) if packet.track_id == o.track => total += packet.dur.get(),
                Ok(Some(_)) => {}
                Ok(None) | Err(_) => break,
            }
        }
        Some(o.seconds(total as i64))
    }
}

struct Resampler {
    step: f64,
    at: f64,
    frames: Vec<[f32; 2]>,
}

impl Resampler {
    fn new(from: f64) -> Resampler {
        Resampler { step: from / f64::from(RATE), at: 0.0, frames: Vec::new() }
    }

    fn same(&self) -> bool {
        (self.step - 1.0).abs() < 1e-9
    }

    fn push(&mut self, input: impl Iterator<Item = [f32; 2]>, out: &mut Vec<f32>) {
        if self.same() {
            out.extend(input.flatten());
            return;
        }
        let mut input = input.peekable();
        if self.frames.is_empty()
            && let Some(first) = input.peek()
        {
            self.frames.push(*first);
        }
        self.frames.extend(input);
    }

    fn close(&mut self) {
        if let Some(&last) = self.frames.last() {
            self.frames.extend([last, last]);
        }
    }

    fn reset(&mut self) {
        self.frames.clear();
        self.at = 0.0;
    }

    fn drain(&mut self, out: &mut Vec<f32>, most: usize) {
        let frames = &self.frames;
        for _ in 0..most {
            let i = self.at as usize;
            if i + 3 >= frames.len() {
                break;
            }
            let t = (self.at - i as f64) as f32;
            let (a, b, c, d) = (frames[i], frames[i + 1], frames[i + 2], frames[i + 3]);
            for ch in 0..CHANNELS {
                out.push(hermite(a[ch], b[ch], c[ch], d[ch], t));
            }
            self.at += self.step;
        }
        let done = (self.at as usize).min(self.frames.len());
        self.frames.drain(..done);
        self.at -= done as f64;
    }
}

const MOST_FRAMES: usize = 8192;

pub(crate) fn hermite(y0: f32, y1: f32, y2: f32, y3: f32, t: f32) -> f32 {
    let c1 = 0.5 * (y2 - y0);
    let c2 = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
    let c3 = 0.5 * (y3 - y0) + 1.5 * (y1 - y2);
    ((c3 * t + c2) * t + c1) * t + y1
}

struct Decoding {
    opened: Opened,
    skip: u64,
    time: f64,
    ended: bool,
    resampler: Resampler,
    packet: Vec<f32>,
}

pub(super) struct Sound {
    data: Arc<dyn Ranged>,
    local: bool,
    duration: f64,
    decoding: Mutex<Decoding>,
}

pub(super) fn open(source: Source) -> Result<(Box<dyn Backend>, Info, Format), String> {
    let (data, local): (Arc<dyn Ranged>, bool) = match source {
        Source::Bytes(bytes) => (Arc::new(Memory(bytes)), true),
        Source::File(file) => (Arc::new(Disk(file)), true),
        Source::Ranged(ranged) => (ranged, false),
    };
    let opened = Opened::new(&data)?;
    let duration = match opened.frames {
        Some(frames) => opened.seconds(i64::try_from(frames).unwrap_or(i64::MAX)),
        None if local => Opened::scanned(&data).unwrap_or(f64::NAN),
        None => f64::NAN,
    };
    let format = Format { rate: opened.rate, channels: opened.channels };
    let info = Info { duration, width: 0, height: 0, audio: true, video: false };
    let decoding = Decoding { resampler: Resampler::new(opened.rate), opened, skip: 0, time: 0.0, ended: false, packet: Vec::new() };
    Ok((Box::new(Sound { data, local, duration, decoding: Mutex::new(decoding) }), info, format))
}

impl Backend for Sound {
    fn restart(&self, from: f64) -> Result<(), String> {
        let mut decoding = lock(&self.decoding);
        let d = &mut *decoding;
        let from = from.max(0.0);
        d.resampler.reset();
        (d.skip, d.time, d.ended) = (0, from, false);
        if self.duration.is_finite() && from >= self.duration {
            (d.time, d.ended) = (self.duration, true);
            return Ok(());
        }
        let mode = if self.local { SeekMode::Accurate } else { SeekMode::Coarse };
        let to = SeekTo::Time { time: Time::try_from_secs_f64(from).unwrap_or_default(), track_id: Some(d.opened.track) };
        match d.opened.format.seek(mode, to) {
            Ok(seeked) => {
                d.opened.decoder.reset();
                let (actual, required) = (d.opened.seconds(seeked.actual_ts.get()), d.opened.seconds(seeked.required_ts.get()));
                d.skip = ((required - actual).max(0.0) * d.opened.rate).round() as u64;
                Ok(())
            }
            Err(Error::SeekError(SeekErrorKind::OutOfRange)) => {
                d.ended = true;
                Ok(())
            }
            Err(_) if self.local => {
                d.opened = Opened::new(&self.data)?;
                d.skip = (from * d.opened.rate).round() as u64;
                Ok(())
            }
            Err(e) => Err(format!("cannot seek to {from} s: {e}")),
        }
    }

    fn next_video(&self) -> Pull<Frame> {
        Pull::End
    }

    fn interrupt(&self) {
        self.data.interrupt();
    }

    fn next_audio(&self) -> Pull<Pcm> {
        let mut decoding = lock(&self.decoding);
        let d = &mut *decoding;
        let mut samples = Vec::new();
        d.resampler.drain(&mut samples, MOST_FRAMES);
        while samples.is_empty() {
            if d.ended {
                return Pull::End;
            }
            let mut packet = std::mem::take(&mut d.packet);
            packet.clear();
            match d.opened.next(&mut packet) {
                Ok(Some(channels)) => {
                    let frames = packet.chunks_exact(channels);
                    let skip = usize::try_from(d.skip).unwrap_or(usize::MAX).min(frames.len());
                    d.skip -= skip as u64;
                    d.resampler.push(frames.skip(skip).map(|f| [f[0], if channels > 1 { f[1] } else { f[0] }]), &mut samples);
                }
                Ok(None) => {
                    d.resampler.close();
                    d.ended = true;
                }
                Err(e) => return Pull::Failed(e),
            }
            d.packet = packet;
            d.resampler.drain(&mut samples, MOST_FRAMES);
        }
        let time = d.time;
        d.time += (samples.len() / CHANNELS) as f64 / f64::from(RATE);
        Pull::Item(Pcm { time, samples })
    }

    fn stop(&self) {}
}

#[cfg(test)]
#[path = "sound_tests.rs"]
pub(crate) mod tests;
