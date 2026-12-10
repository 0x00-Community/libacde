use super::*;

pub(crate) fn wav(rate: u32, channels: u16, freq: f64, seconds: f64) -> Vec<u8> {
    let frames = (f64::from(rate) * seconds) as u32;
    let data_len = frames * u32::from(channels) * 2;
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * u32::from(channels) * 2).to_le_bytes());
    out.extend_from_slice(&(channels * 2).to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for i in 0..frames {
        let v = ((std::f64::consts::TAU * freq * f64::from(i) / f64::from(rate)).sin() * 0.5 * 32767.0) as i16;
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

fn drained(backend: &dyn Backend) -> (Vec<f32>, Vec<f64>) {
    let (mut left, mut times) = (Vec::new(), Vec::new());
    loop {
        match backend.next_audio() {
            Pull::Item(pcm) => {
                times.push(pcm.time);
                left.extend(pcm.samples.as_chunks::<CHANNELS>().0.iter().map(|f| f[0]));
            }
            Pull::End => return (left, times),
            Pull::Wait => {}
            Pull::Failed(e) => panic!("{e}"),
        }
    }
}

#[test]
fn a_sound_is_decoded_to_stereo_at_the_output_rate_and_timed() {
    let bytes: Arc<[u8]> = wav(22050, 1, 220.0, 1.0).into();
    let (backend, info, format) = open(Source::Bytes(bytes)).expect("a wav");
    assert_eq!((info.audio, info.video), (true, false));
    assert!((info.duration - 1.0).abs() < 1e-6, "{}", info.duration);
    assert_eq!(format, Format { rate: 22050.0, channels: 1 });
    let (left, times) = drained(&*backend);
    assert!((left.len() as f64 - 48000.0).abs() <= 4.0, "{} frames at 48 kHz", left.len());
    let f = crossings(&left[..47000]) * 48000.0;
    assert!((f - 220.0).abs() < 0.5, "{f}");
    assert_eq!(times[0], 0.0);
    assert!(times.windows(2).all(|w| w[1] > w[0]));
    backend.restart(0.5).expect("a seek");
    let (rest, times) = drained(&*backend);
    assert!((times[0] - 0.5).abs() < 1e-9, "{}", times[0]);
    assert!((rest.len() as f64 - 24000.0).abs() <= 4.0, "{} frames after 0.5 s", rest.len());
    backend.restart(5.0).expect("past the end");
    assert!(matches!(backend.next_audio(), Pull::End));
}

#[test]
fn what_is_not_audio_does_not_open() {
    assert!(open(Source::Bytes(Arc::from(&b"<html>not audio</html>"[..]))).is_err());
    assert!(open(Source::Bytes(Arc::from(&b""[..]))).is_err());
}

#[test]
fn resampling_in_pieces_matches_resampling_at_once() {
    let input: Vec<[f32; 2]> = (0..5000).map(|i| [(i as f32 * 0.01).sin(), (i as f32 * 0.02).cos()]).collect();
    let mut whole = Vec::new();
    let mut at_once = Resampler::new(44100.0);
    at_once.push(input.iter().copied(), &mut whole);
    at_once.finish(&mut whole);
    let mut pieces = Vec::new();
    let mut piecewise = Resampler::new(44100.0);
    for chunk in input.chunks(333) {
        piecewise.push(chunk.iter().copied(), &mut pieces);
    }
    piecewise.finish(&mut pieces);
    assert_eq!(whole.len(), pieces.len());
    let most = whole.iter().zip(&pieces).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
    assert!(most < 1e-5, "pieces differ by {most}");
    let expected = (5000.0 * 48000.0 / 44100.0_f64).ceil() as usize;
    assert!((whole.len() / CHANNELS).abs_diff(expected) <= 1, "{} frames", whole.len() / CHANNELS);
}
