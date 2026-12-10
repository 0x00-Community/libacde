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

fn resampled(from: f64, input: &[[f32; 2]], piece: usize, most: usize) -> (Vec<f32>, usize) {
    let mut resampler = Resampler::new(from);
    let (mut out, mut largest) = (Vec::new(), 0);
    let mut drain = |resampler: &mut Resampler, out: &mut Vec<f32>| loop {
        let before = out.len();
        resampler.drain(out, most);
        let made = (out.len() - before) / CHANNELS;
        largest = largest.max(made);
        if made == 0 {
            break;
        }
    };
    for chunk in input.chunks(piece) {
        resampler.push(chunk.iter().copied(), &mut out);
        drain(&mut resampler, &mut out);
    }
    resampler.close();
    drain(&mut resampler, &mut out);
    (out, largest)
}

#[test]
fn resampling_in_pieces_matches_resampling_at_once() {
    let input: Vec<[f32; 2]> = (0..5000).map(|i| [(i as f32 * 0.01).sin(), (i as f32 * 0.02).cos()]).collect();
    let (whole, _) = resampled(44100.0, &input, input.len(), usize::MAX);
    let (pieces, _) = resampled(44100.0, &input, 333, usize::MAX);
    assert_eq!(whole.len(), pieces.len());
    let most = whole.iter().zip(&pieces).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
    assert!(most < 1e-5, "pieces differ by {most}");
    let expected = (5000.0 * 48000.0 / 44100.0_f64).ceil() as usize;
    assert!((whole.len() / CHANNELS).abs_diff(expected) <= 1, "{} frames", whole.len() / CHANNELS);
}

#[test]
fn a_resampler_puts_out_a_bounded_number_of_frames_at_a_time() {
    let input: Vec<[f32; 2]> = (0..20_000).map(|i| [(i as f32 * 0.01).sin(); 2]).collect();
    let (bounded, largest) = resampled(3000.0, &input, input.len(), 1000);
    assert!(largest <= 1000, "{largest} frames at once");
    let (free, _) = resampled(3000.0, &input, input.len(), usize::MAX);
    assert_eq!(bounded, free, "the rest waits for the next pull");
    assert_eq!(bounded.len() / CHANNELS, 20_000 * 16);
}

fn with_header(bytes: &mut [u8], rate: u32, channels: u16) {
    bytes[22..24].copy_from_slice(&channels.to_le_bytes());
    bytes[24..28].copy_from_slice(&rate.to_le_bytes());
    bytes[28..32].copy_from_slice(&(rate * u32::from(channels) * 2).to_le_bytes());
    bytes[32..34].copy_from_slice(&(channels * 2).to_le_bytes());
}

#[test]
fn a_sound_that_claims_a_rate_or_channels_no_one_plays_is_refused() {
    for (rate, channels) in [(1, 2), (0, 2), (2999, 1), (768_001, 2), (44_100, 0)] {
        let mut bytes = wav(44_100, 2, 440.0, 0.5);
        with_header(&mut bytes, rate, channels);
        let opened = open(Source::Bytes(bytes.into()));
        assert!(opened.is_err(), "{rate} Hz, {channels} channels");
    }
    for rate in [8_000, 22_050, 44_100, 96_000, 192_000] {
        let bytes: Arc<[u8]> = wav(rate, 2, 440.0, 0.25).into();
        let (backend, info, _) = open(Source::Bytes(bytes)).unwrap_or_else(|e| panic!("{rate} Hz: {e}"));
        assert!((info.duration - 0.25).abs() < 1e-3, "{rate} Hz: {}", info.duration);
        let (left, _) = drained(&*backend);
        assert!((left.len() as f64 - 12_000.0).abs() <= 4.0, "{rate} Hz: {} frames", left.len());
        let f = crossings(&left[..11_000]) * 48_000.0;
        assert!((f - 440.0).abs() < 1.0, "{rate} Hz: {f} Hz");
    }
}
