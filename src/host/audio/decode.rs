#![allow(clippy::needless_range_loop)]

use std::collections::VecDeque;
use std::io::{Cursor, Read, Seek, SeekFrom};
use std::sync::{Arc, Mutex};

use symphonia::core::codecs::CodecParameters;
use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
use symphonia::core::errors::Error;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo, Track};
use symphonia::core::io::{MediaSource, MediaSourceStream};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::units::{Time, TimeBase, Timestamp};

use super::graph::{AudioData, hermite};
use crate::media::{Backend, Frame, Info, Pcm, Player, Pull, RATE as PLAYER_RATE, Source};

struct Opened {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    track: u32,
    rate: f64,
    channels: usize,
    duration: Option<f64>,
}

fn open<B: AsRef<[u8]> + Send + Sync + 'static>(bytes: B) -> Result<Opened, String> {
    open_source(Box::new(Cursor::new(bytes)))
}

const MIN_RATE: u32 = 3000;
const MAX_RATE: u32 = 768_000;
const MAX_CHANNELS: usize = 32;
const CHUNK_FRAMES: usize = 4096;

fn open_source(source: Box<dyn MediaSource>) -> Result<Opened, String> {
    let source = MediaSourceStream::new(source, Default::default());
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
    let rate = params.sample_rate.ok_or("no sample rate")?;
    if !(MIN_RATE..=MAX_RATE).contains(&rate) {
        return Err(format!("unsupported audio: a sample rate of {rate} Hz (decoders take {MIN_RATE} to {MAX_RATE})"));
    }
    let channels = params.channels.as_ref().map_or(0, |c| c.count());
    if channels > MAX_CHANNELS {
        return Err(format!("unsupported audio: {channels} channels (at most {MAX_CHANNELS})"));
    }
    let decoder = symphonia::default::get_codecs()
        .make_audio_decoder(params, &AudioDecoderOptions::default().gapless(true))
        .map_err(|e| format!("unsupported codec: {e}"))?;
    let rate = f64::from(rate);
    let duration = track.num_frames.map(|n| to_seconds(track.time_base, n as i64, rate));
    let track = track.id;
    Ok(Opened { format, decoder, track, rate, channels, duration })
}

fn next(o: &mut Opened, out: &mut Vec<f32>, channels: &mut usize) -> Result<bool, String> {
    loop {
        let packet = match o.format.next_packet() {
            Ok(Some(packet)) => packet,
            Ok(None) => return Ok(false),
            Err(Error::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(false),
            Err(Error::ResetRequired) => {
                o.decoder.reset();
                continue;
            }
            Err(e) => return Err(e.to_string()),
        };
        if packet.track_id != o.track {
            continue;
        }
        match o.decoder.decode(&packet) {
            Ok(decoded) => {
                *channels = decoded.spec().channels().count();
                if *channels == 0 || *channels > MAX_CHANNELS {
                    return Err(format!("unsupported audio: a packet of {channels} channels"));
                }
                decoded.copy_to_vec_interleaved(out);
                return Ok(true);
            }
            Err(Error::DecodeError(_)) | Err(Error::IoError(_)) => continue,
            Err(e) => return Err(e.to_string()),
        }
    }
}

pub fn decode_all<B: AsRef<[u8]> + Send + Sync + 'static>(bytes: B, rate: f64) -> Result<AudioData, String> {
    let mut o = open(bytes)?;
    let mut channels = o.channels.max(1);
    let mut planar: Vec<Vec<f32>> = Vec::new();
    let mut packet = Vec::new();
    while next(&mut o, &mut packet, &mut channels)? {
        if planar.len() < channels {
            let len = planar.first().map_or(0, Vec::len);
            planar.resize_with(channels, || vec![0.0; len]);
        }
        for frame in packet.chunks_exact(channels) {
            for (c, v) in frame.iter().enumerate() {
                planar[c].push(*v);
            }
        }
    }
    if planar.is_empty() || planar[0].is_empty() {
        return Err("no audio in the data".into());
    }
    if (o.rate - rate).abs() > 0.5 {
        for channel in &mut planar {
            *channel = resample(channel, o.rate, rate);
        }
    }
    Ok(AudioData { rate, channels: planar })
}

fn resample(samples: &[f32], from: f64, to: f64) -> Vec<f32> {
    let n = samples.len();
    if n == 0 {
        return Vec::new();
    }
    let len = ((n as f64) * to / from).round().max(1.0) as usize;
    let at = |i: isize| samples[i.clamp(0, n as isize - 1) as usize];
    let step = from / to;
    (0..len)
        .map(|k| {
            let x = k as f64 * step;
            let i = x.floor() as isize;
            hermite(at(i - 1), at(i), at(i + 1), at(i + 2), (x - i as f64) as f32)
        })
        .collect()
}

struct Reader {
    source: Arc<Source>,
    at: u64,
    len: Option<u64>,
}

impl Read for Reader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.source.read_at(self.at, buf)?;
        self.at += n as u64;
        Ok(n)
    }
}

impl Seek for Reader {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        let at = match to {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::Current(d) => self.at.checked_add_signed(d),
            SeekFrom::End(d) => self.len.and_then(|len| len.checked_add_signed(d)),
        };
        self.at = at.ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "seeking outside the media"))?;
        Ok(self.at)
    }
}

impl MediaSource for Reader {
    fn is_seekable(&self) -> bool {
        self.len.is_some()
    }

    fn byte_len(&self) -> Option<u64> {
        self.len
    }
}

fn reader(source: &Arc<Source>) -> Box<dyn MediaSource> {
    let len = source.len_until(&|| false).ok();
    Box::new(Reader { source: source.clone(), at: 0, len })
}

struct Resampler {
    step: f64,
    at: f64,
    history: VecDeque<[f32; 2]>,
}

impl Resampler {
    fn new(from: f64) -> Self {
        Resampler { step: from / f64::from(PLAYER_RATE), at: 0.0, history: VecDeque::new() }
    }

    fn push(&mut self, frame: [f32; 2], out: &mut Vec<f32>) {
        if self.step == 1.0 {
            out.extend_from_slice(&frame);
            return;
        }
        if self.history.is_empty() {
            self.history.push_back(frame);
        }
        self.history.push_back(frame);
        if self.history.len() < 4 {
            return;
        }
        let h = [self.history[0], self.history[1], self.history[2], self.history[3]];
        while self.at < 1.0 {
            let t = self.at as f32;
            out.extend((0..2).map(|c| hermite(h[0][c], h[1][c], h[2][c], h[3][c], t)));
            self.at += self.step;
        }
        self.at -= 1.0;
        self.history.pop_front();
    }

    fn finish(&mut self, out: &mut Vec<f32>) {
        if let Some(&last) = self.history.back() {
            self.push(last, out);
            self.push(last, out);
        }
        self.history.clear();
    }
}

const COARSE_MARGIN: f64 = 1.0;

struct Decoding {
    o: Opened,
    source: Arc<Source>,
    duration: f64,
    time: f64,
    skip: u64,
    resampler: Resampler,
    packet: Vec<f32>,
    taken: usize,
    ended: bool,
}

pub(crate) struct Sound(Mutex<Decoding>);

pub(crate) fn player(source: Source) -> Result<Player, String> {
    let remote = source.remote().cloned();
    let failed = |e: String| remote.as_ref().and_then(crate::media::remote::Remote::failure).unwrap_or(e);
    let source = Arc::new(source);
    let o = open_source(reader(&source)).map_err(failed)?;
    let scanned = || match &*source {
        Source::Bytes(bytes) => scan_duration(bytes.clone()),
        _ => None,
    };
    let duration = o.duration.or_else(scanned).unwrap_or(f64::NAN);
    let resampler = Resampler::new(o.rate);
    let decoding = Decoding { o, source, duration, time: 0.0, skip: 0, resampler, packet: Vec::new(), taken: 0, ended: false };
    let info = Info { duration, width: 0, height: 0, audio: true, video: false };
    Player::with_backend(Box::new(Sound(Mutex::new(decoding))), info, remote)
}

impl Decoding {
    fn seek(&mut self, seconds: f64) -> Result<(), String> {
        let seconds = if self.duration.is_finite() { seconds.clamp(0.0, self.duration) } else { seconds.max(0.0) };
        self.resampler = Resampler::new(self.o.rate);
        self.ended = false;
        self.packet.clear();
        self.taken = 0;
        let base = track_of(&*self.o.format, self.o.track).and_then(|t| t.time_base);
        let track = Some(self.o.track);
        let at = |seconds: f64| SeekTo::Time { time: Time::try_from_secs_f64(seconds.max(0.0)).unwrap_or_default(), track_id: track };
        let early =
            self.o.format.seek(SeekMode::Coarse, at(seconds - COARSE_MARGIN)).ok().filter(|s| to_seconds(base, s.actual_ts.get(), self.o.rate) <= seconds);
        let seeked = match early {
            Some(seeked) => Ok(seeked),
            None => self.o.format.seek(SeekMode::Accurate, at(seconds)),
        };
        match seeked {
            Ok(seeked) => {
                self.o.decoder.reset();
                let actual = to_seconds(base, seeked.actual_ts.get(), self.o.rate);
                self.skip = ((seconds - actual).max(0.0) * self.o.rate).round() as u64;
                self.time = actual + self.skip as f64 / self.o.rate;
            }
            Err(_) => {
                self.o = open_source(reader(&self.source))?;
                self.skip = (seconds * self.o.rate).round() as u64;
                self.time = seconds;
            }
        }
        Ok(())
    }

    fn next(&mut self) -> Pull<Pcm> {
        if self.ended {
            return Pull::End;
        }
        let channels = self.o.channels.max(1);
        let mut samples = Vec::new();
        if self.taken * channels >= self.packet.len() {
            let mut decoded = self.o.channels.max(1);
            let mut packet = std::mem::take(&mut self.packet);
            packet.clear();
            self.taken = 0;
            match next(&mut self.o, &mut packet, &mut decoded) {
                Ok(true) => self.o.channels = decoded,
                Ok(false) => {
                    self.ended = true;
                    self.resampler.finish(&mut samples);
                }
                Err(e) => return Pull::Failed(e),
            }
            self.packet = packet;
        }
        let channels = self.o.channels.max(1);
        let frames = &self.packet[(self.taken * channels).min(self.packet.len())..];
        let chunk = frames.chunks_exact(channels).take(CHUNK_FRAMES);
        let mut used = 0;
        for frame in chunk {
            used += 1;
            if self.skip > 0 {
                self.skip -= 1;
                continue;
            }
            let right = if channels > 1 { frame[1] } else { frame[0] };
            self.resampler.push([frame[0], right], &mut samples);
        }
        self.taken += used;
        if samples.is_empty() {
            return if self.ended { Pull::End } else { Pull::Wait };
        }
        let time = self.time;
        self.time += (samples.len() / 2) as f64 / f64::from(PLAYER_RATE);
        Pull::Item(Pcm { time, samples })
    }
}

impl Backend for Sound {
    fn restart(&self, from: f64) -> Result<(), String> {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).seek(from)
    }

    fn next_video(&self) -> Pull<Frame> {
        Pull::End
    }

    fn next_audio(&self) -> Pull<Pcm> {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).next()
    }

    fn stop(&self) {}
}

fn scan_duration(bytes: Arc<[u8]>) -> Option<f64> {
    let mut o = open(bytes).ok()?;
    let base = track_of(&*o.format, o.track)?.time_base;
    let mut total: u64 = 0;
    loop {
        match o.format.next_packet() {
            Ok(Some(packet)) if packet.track_id == o.track => total += packet.dur.get(),
            Ok(Some(_)) => {}
            Ok(None) | Err(_) => break,
        }
    }
    Some(to_seconds(base, total as i64, o.rate))
}

fn track_of(format: &dyn FormatReader, id: u32) -> Option<&Track> {
    format.tracks().iter().find(|t| t.id == id)
}

fn to_seconds(base: Option<TimeBase>, ts: i64, rate: f64) -> f64 {
    match base.and_then(|b| b.calc_time(Timestamp::new(ts))) {
        Some(t) => t.as_secs_f64(),
        None => ts as f64 / rate,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn wav(rate: u32, channels: u16, freq: f64, seconds: f64) -> Vec<u8> {
        let frames = (rate as f64 * seconds) as u32;
        let data_len = frames * channels as u32 * 2;
        let mut out = Vec::new();
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + data_len).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&channels.to_le_bytes());
        out.extend_from_slice(&rate.to_le_bytes());
        out.extend_from_slice(&(rate * channels as u32 * 2).to_le_bytes());
        out.extend_from_slice(&(channels * 2).to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data_len.to_le_bytes());
        for i in 0..frames {
            let v = ((std::f64::consts::TAU * freq * i as f64 / rate as f64).sin() * 0.5 * 32767.0) as i16;
            for _ in 0..channels {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        out
    }

    fn crossings(samples: &[f32]) -> f64 {
        let ups: Vec<usize> = samples.windows(2).enumerate().filter(|(_, w)| w[0] < 0.0 && w[1] >= 0.0).map(|(i, _)| i).collect();
        (ups.len() - 1) as f64 / (ups[ups.len() - 1] - ups[0]) as f64
    }

    #[test]
    fn decodes_a_wav_and_resamples_it() {
        let bytes: Arc<[u8]> = wav(44100, 2, 441.0, 0.5).into();
        let data = decode_all(bytes, 48000.0).unwrap();
        assert_eq!(data.channels.len(), 2);
        assert_eq!(data.rate, 48000.0);
        assert!((data.len() as f64 - 24000.0).abs() <= 1.0, "{}", data.len());
        let f = crossings(&data.channels[0]) * 48000.0;
        assert!((f - 441.0).abs() < 0.5, "{f}");
        let peak = data.channels[1].iter().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!((peak - 0.5).abs() < 0.01, "{peak}");
    }

    #[test]
    fn a_file_that_declares_an_impossible_rate_or_channel_count_is_refused_at_once() {
        for (rate, channels) in [(1, 1), (0, 1), (2999, 2), (800_000, 2), (48000, 10_000)] {
            let bytes: Arc<[u8]> = wav(rate, channels, 1.0, 0.0).into();
            let started = std::time::Instant::now();
            assert!(player(Source::Bytes(bytes.clone())).is_err(), "{rate} Hz, {channels} channels");
            assert!(decode_all(bytes, 48000.0).is_err(), "{rate} Hz, {channels} channels");
            assert!(started.elapsed() < std::time::Duration::from_secs(1), "{rate} Hz took {:?}", started.elapsed());
        }
    }

    #[test]
    fn one_pull_hands_out_a_bounded_amount() {
        let bytes: Arc<[u8]> = wav(3000, 1, 100.0, 2.0).into();
        let player = player(Source::Bytes(bytes)).unwrap();
        let mut total = 0;
        let mut chunk = vec![0f32; 1 << 20];
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !player.audio_drained() && std::time::Instant::now() < deadline {
            let n = player.take_audio(&mut chunk);
            total += n;
            if n == 0 {
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        }
        assert!((total as f64 / 2.0 / 48000.0 - 2.0).abs() < 0.01, "{total}");
        let mut d = Decoding {
            o: open(wav(3000, 1, 100.0, 2.0)).unwrap(),
            source: Arc::new(Source::Bytes(Arc::from(&b""[..]))),
            duration: 2.0,
            time: 0.0,
            skip: 0,
            resampler: Resampler::new(3000.0),
            packet: Vec::new(),
            taken: 0,
            ended: false,
        };
        let mut largest = 0;
        loop {
            match d.next() {
                Pull::Item(pcm) => largest = largest.max(pcm.samples.len()),
                Pull::Wait => {}
                Pull::End | Pull::Failed(_) => break,
            }
        }
        assert!(largest > 0 && largest <= CHUNK_FRAMES * 16 * 2 + 8, "one pull handed out {largest} samples");
    }

    #[test]
    fn rejects_what_is_not_audio() {
        assert!(decode_all(Arc::from(&b"<html>not audio</html>"[..]), 48000.0).is_err());
        assert!(player(Source::Bytes(Arc::from(&b""[..]))).is_err());
    }

    fn drain(player: &Player) -> Vec<f32> {
        let mut all = Vec::new();
        let mut chunk = vec![0f32; 4096];
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !player.audio_drained() && std::time::Instant::now() < deadline {
            let n = player.take_audio(&mut chunk);
            all.extend_from_slice(&chunk[..n]);
            if n == 0 {
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        }
        all
    }

    fn left(samples: &[f32]) -> Vec<f32> {
        samples.chunks_exact(2).map(|f| f[0]).collect()
    }

    #[test]
    fn plays_resampled_off_the_mixer_seeks_and_ends() {
        let bytes: Arc<[u8]> = wav(22050, 1, 220.0, 1.0).into();
        let player = player(Source::Bytes(bytes.clone())).unwrap();
        assert!((player.info().duration - 1.0).abs() < 1e-6, "{}", player.info().duration);
        assert!(player.info().audio && !player.info().video);
        let samples = left(&drain(&player));
        assert!((samples.len() as f64 - 48000.0).abs() <= 8.0, "{}", samples.len());
        let f = crossings(&samples[..47000]) * 48000.0;
        assert!((f - 220.0).abs() < 0.5, "{f}");
        let peak = samples.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!((peak - 0.5).abs() < 0.01, "{peak}");

        let player = super::player(Source::Bytes(bytes)).unwrap();
        player.seek(0.5);
        let rest = left(&drain(&player));
        assert!((rest.len() as f64 - 24000.0).abs() <= 8.0, "{}", rest.len());
        assert!(player.seeked());
    }

    #[test]
    fn reads_a_file_by_range_like_a_remote_source() {
        let path = format!("{}/tests/fixtures/media/tone2.mp3", env!("CARGO_MANIFEST_DIR"));
        let file = std::fs::File::open(&path).unwrap();
        let player = player(Source::File(file)).unwrap();
        let duration = player.info().duration;
        assert!((duration - 0.33).abs() < 0.05, "{duration}");
        let samples = drain(&player);
        assert!(((samples.len() / 2) as f64 / 48000.0 - duration).abs() < 0.05, "{} samples", samples.len());
        assert!(samples.iter().any(|v| v.abs() > 0.05));
    }
}
