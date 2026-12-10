#![allow(clippy::needless_range_loop)]

use std::io::Cursor;

use symphonia::core::codecs::CodecParameters;
use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
use symphonia::core::errors::Error;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;

use super::graph::{AudioData, hermite};

struct Opened {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    track: u32,
    rate: f64,
    channels: usize,
}

fn open<B: AsRef<[u8]> + Send + Sync + 'static>(bytes: B) -> Result<Opened, String> {
    let source = MediaSourceStream::new(Box::new(Cursor::new(bytes)), Default::default());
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
    let rate = params.sample_rate.ok_or("no sample rate")? as f64;
    if !crate::media::SAMPLE_RATES.contains(&rate) {
        return Err(format!("unsupported audio: a sample rate of {rate} Hz"));
    }
    let channels = match &params.channels {
        Some(channels) if channels.count() == 0 => return Err("unsupported audio: no channels".into()),
        Some(channels) => channels.count(),
        None => 0,
    };
    let track = track.id;
    Ok(Opened { format, decoder, track, rate, channels })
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

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::media::wav;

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
    fn rejects_what_is_not_audio() {
        assert!(decode_all(Arc::from(&b"<html>not audio</html>"[..]), 48000.0).is_err());
        assert!(decode_all(Arc::from(&b""[..]), 48000.0).is_err());
        for (rate, channels) in [(1u32, 2u16), (0, 2), (44_100, 0)] {
            let mut bytes = wav(44_100, 2, 440.0, 0.5);
            bytes[22..24].copy_from_slice(&channels.to_le_bytes());
            bytes[24..28].copy_from_slice(&rate.to_le_bytes());
            assert!(decode_all(Arc::<[u8]>::from(bytes), 48000.0).is_err(), "{rate} Hz, {channels} channels");
        }
    }
}
