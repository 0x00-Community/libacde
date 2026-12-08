use std::sync::mpsc::{Sender, channel};
use std::time::Duration;

use acde::media::codec::{Chunk, Config, Input, Instance, Output, Sink, supported};
#[cfg(any(target_os = "macos", target_os = "linux"))]
use acde::media::codec::{Encoded, Picture, Sound};

struct Packets {
    codec: String,
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    width: u32,
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    height: u32,
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    sample_rate: u32,
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    channels: u32,
    description: Vec<u8>,
    chunks: Vec<Chunk>,
}

fn hex(text: &str) -> Vec<u8> {
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).expect("hex")).collect()
}

fn packets(name: &str) -> Packets {
    let path = format!("{}/tests/fixtures/media/{name}", env!("CARGO_MANIFEST_DIR"));
    let json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).expect("fixture")).expect("json");
    let chunks = json["packets"]
        .as_array()
        .expect("packets")
        .iter()
        .map(|p| Chunk {
            data: hex(p["data"].as_str().unwrap()),
            timestamp: p["timestamp"].as_i64().unwrap(),
            duration: p["duration"].as_i64(),
            key: p["key"].as_bool().unwrap(),
        })
        .collect();
    Packets {
        codec: json["codec"].as_str().unwrap().to_owned(),
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        width: json["width"].as_u64().unwrap_or(0) as u32,
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        height: json["height"].as_u64().unwrap_or(0) as u32,
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        sample_rate: json["sampleRate"].as_u64().unwrap_or(0) as u32,
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        channels: json["channels"].as_u64().unwrap_or(0) as u32,
        description: hex(json["description"].as_str().unwrap_or("")),
        chunks,
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn have(config: &Config) -> bool {
    let here = supported(config);
    if cfg!(target_os = "macos") {
        assert!(here, "{} on macOS", config.codec());
    } else if !here {
        eprintln!("{}: this system's GStreamer plugins cannot do it; skipped", config.codec());
    }
    here
}

enum Event {
    Output(Output),
    Flushed(u32, Result<(), String>),
    Failed(String),
}

struct Collect(Sender<Event>);

impl Sink for Collect {
    fn output(&mut self, output: Output) -> bool {
        self.0.send(Event::Output(output)).is_ok()
    }
    fn flushed(&mut self, id: u32, result: Result<(), String>) {
        _ = self.0.send(Event::Flushed(id, result));
    }
    fn failed(&mut self, message: String) {
        _ = self.0.send(Event::Failed(message));
    }
}

fn decode(config: Config, chunks: &[Chunk]) -> Result<Vec<acde::media::codec::Picture>, String> {
    let (tx, rx) = channel();
    let codec = Instance::start(config, Collect(tx))?;
    for chunk in chunks {
        assert!(codec.push(Input::Chunk(chunk.clone())));
    }
    assert!(codec.flush(1));
    let mut pictures = Vec::new();
    loop {
        match rx.recv_timeout(Duration::from_secs(10)).expect("the decoder answers") {
            Event::Output(Output::Picture(p)) => pictures.push(p),
            Event::Output(other) => panic!("a decoder gave {other:?}"),
            Event::Flushed(1, result) => return result.map(|_| pictures),
            Event::Flushed(..) => panic!("another flush"),
            Event::Failed(message) => return Err(message),
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn mean(rgba: &[u8]) -> [u32; 3] {
    let n = (rgba.len() / 4) as u32;
    let mut sum = [0u32; 3];
    for px in rgba.as_chunks::<4>().0 {
        for c in 0..3 {
            sum[c] += u32::from(px[c]);
        }
    }
    sum.map(|s| s / n)
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn near(a: [u32; 3], b: [u32; 3], tolerance: u32) -> bool {
    a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= tolerance)
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn h264_with_b_frames_decodes_in_presentation_order() {
    let p = packets("clip.h264.json");
    let config = Config::VideoDecoder { codec: p.codec.clone(), description: Some(p.description.clone()), coded: Some((p.width, p.height)), realtime: false };
    if !have(&config) {
        return;
    }
    let pictures = decode(config, &p.chunks).expect("decoded");
    let times: Vec<i64> = pictures.iter().map(|p| p.timestamp).collect();
    assert_eq!(times, (0..10).map(|i| i * 100_000).collect::<Vec<_>>(), "presentation order, every frame");
    for picture in &pictures {
        assert_eq!((picture.width, picture.height, picture.rgba.len()), (64, 48, 64 * 48 * 4));
        assert!(near(mean(&picture.rgba), [44, 103, 208], 3), "Chrome's colour for an untagged stream (BT.709): {:?}", mean(&picture.rgba));
        assert_eq!(picture.duration, Some(100_000));
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn annex_b_h264_without_a_description_decodes_too() {
    let p = packets("clip.h264.json");
    let units =
        |data: &[u8]| acde::media::codec::bitstream::prefixed_units(data, 4).expect("length-prefixed").into_iter().map(<[u8]>::to_vec).collect::<Vec<_>>();
    let (sets, _) = acde::media::codec::bitstream::avcc_parameter_sets(&p.description).expect("avcC");
    let chunks: Vec<Chunk> = p
        .chunks
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let mut all: Vec<Vec<u8>> = if i == 0 { sets.iter().map(|s| s.to_vec()).collect() } else { Vec::new() };
            all.extend(units(&c.data));
            let refs: Vec<&[u8]> = all.iter().map(Vec::as_slice).collect();
            Chunk { data: acde::media::codec::bitstream::annexb(&refs), ..c.clone() }
        })
        .collect();
    let config = Config::VideoDecoder { codec: p.codec, description: None, coded: None, realtime: false };
    if !have(&config) {
        return;
    }
    let pictures = decode(config, &chunks).expect("decoded");
    assert_eq!(pictures.len(), 10);
    assert!(pictures.windows(2).all(|w| w[0].timestamp < w[1].timestamp));
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn vp9_decodes_from_its_codec_string() {
    let p = packets("blue96.vp9.json");
    let config = Config::VideoDecoder { codec: p.codec.clone(), description: None, coded: None, realtime: false };
    if !supported(&config) {
        eprintln!("this Mac has no VP9 decoder; skipped");
        return;
    }
    let pictures = decode(config, &p.chunks).expect("decoded");
    assert_eq!(pictures.len(), 10);
    assert_eq!((pictures[0].width, pictures[0].height), (96, 72));
    assert!(near(mean(&pictures[0].rgba), [48, 101, 201], 8), "{:?}", mean(&pictures[0].rgba));
}

#[cfg(target_os = "macos")]
#[test]
fn vp9_smaller_than_the_hardware_decoder_takes_is_unsupported() {
    let p = packets("clip.vp9.json");
    let config = Config::VideoDecoder { codec: p.codec.clone(), description: None, coded: Some((64, 48)), realtime: false };
    let bigger = Config::VideoDecoder { codec: p.codec.clone(), description: None, coded: Some((96, 72)), realtime: false };
    if !supported(&bigger) {
        return;
    }
    assert!(!supported(&config));
    let error = decode(Config::VideoDecoder { codec: p.codec, description: None, coded: None, realtime: false }, &p.chunks).expect_err("refused");
    assert!(error.contains("could not start"), "{error}");
}

#[test]
fn a_first_chunk_that_is_not_a_key_frame_is_an_error() {
    let p = packets("clip.h264.json");
    let config = Config::VideoDecoder { codec: p.codec.clone(), description: Some(p.description.clone()), coded: None, realtime: false };
    if !supported(&config) {
        return;
    }
    let error = decode(config, &p.chunks[1..]).expect_err("refused");
    assert!(error.contains("key frame"), "{error}");
}

#[test]
fn unknown_and_mismatched_configs_are_unsupported() {
    assert!(!supported(&Config::VideoDecoder { codec: "avc1".into(), description: None, coded: None, realtime: false }));
    assert!(!supported(&Config::VideoDecoder { codec: "opus".into(), description: None, coded: None, realtime: false }), "an audio codec in a video decoder");
    assert!(!supported(&Config::AudioDecoder { codec: "vp8".into(), sample_rate: 48000, channels: 2, description: None }));
}

#[test]
fn closing_a_codec_ends_its_thread_while_the_page_is_not_reading() {
    struct Stuck {
        entered: Sender<()>,
        release: std::sync::mpsc::Receiver<()>,
        done: Sender<()>,
    }
    impl Sink for Stuck {
        fn output(&mut self, _: Output) -> bool {
            let _ = self.entered.send(());
            let _ = self.release.recv();
            false
        }
        fn flushed(&mut self, _: u32, _: Result<(), String>) {}
        fn failed(&mut self, _: String) {}
    }
    impl Drop for Stuck {
        fn drop(&mut self) {
            let _ = self.done.send(());
        }
    }
    let p = packets("clip.h264.json");
    let config = Config::VideoDecoder { codec: p.codec.clone(), description: Some(p.description.clone()), coded: None, realtime: false };
    if !supported(&config) {
        return;
    }
    let (done, ended) = channel();
    let (entered, waiting) = channel();
    let (release, blocked) = channel();
    let codec = Instance::start(config, Stuck { entered, release: blocked, done }).expect("started");
    for chunk in &p.chunks {
        assert!(codec.push(Input::Chunk(chunk.clone())));
    }
    assert!(codec.flush(1));
    waiting.recv_timeout(Duration::from_secs(5)).expect("decoder output reached the blocked sink");
    let flag = codec.stopping();
    drop(codec);
    assert!(flag.load(std::sync::atomic::Ordering::SeqCst));
    drop(release);
    ended.recv_timeout(Duration::from_secs(5)).expect("the codec thread ended and dropped its sink");
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn decode_audio(config: Config, chunks: &[Chunk]) -> Result<Vec<Sound>, String> {
    let (tx, rx) = channel();
    let codec = Instance::start(config, Collect(tx))?;
    for chunk in chunks {
        assert!(codec.push(Input::Chunk(chunk.clone())));
    }
    assert!(codec.flush(1));
    let mut sounds = Vec::new();
    loop {
        match rx.recv_timeout(Duration::from_secs(10)).expect("the decoder answers") {
            Event::Output(Output::Sound(s)) => sounds.push(s),
            Event::Output(other) => panic!("an audio decoder gave {other:?}"),
            Event::Flushed(1, result) => return result.map(|_| sounds),
            Event::Flushed(..) => panic!("another flush"),
            Event::Failed(message) => return Err(message),
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn audio_config(p: &Packets, description: bool) -> Config {
    Config::AudioDecoder {
        codec: p.codec.clone(),
        sample_rate: p.sample_rate,
        channels: p.channels,
        description: (description && !p.description.is_empty()).then(|| p.description.clone()),
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn plane(sound: &Sound, channel: u32) -> &[f32] {
    let frames = sound.frames as usize;
    &sound.planar[channel as usize * frames..(channel as usize + 1) * frames]
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn rms(samples: &[f32]) -> f32 {
    (samples.iter().map(|s| s * s).sum::<f32>() / samples.len().max(1) as f32).sqrt()
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn joined(sounds: &[Sound], channel: u32) -> Vec<f32> {
    sounds.iter().flat_map(|s| plane(s, channel).to_vec()).collect()
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn frequency(samples: &[f32], rate: u32) -> f32 {
    let middle = &samples[samples.len() / 8..samples.len() * 7 / 8];
    let similarity = |lag: usize| middle.iter().zip(&middle[lag..]).map(|(a, b)| a * b).sum::<f32>();
    let lag = (rate as usize / 2000..=rate as usize / 100).max_by(|&a, &b| similarity(a).total_cmp(&similarity(b))).expect("a lag");
    rate as f32 / lag as f32
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn aac_decodes_a_chunk_at_a_time_like_chrome() {
    let p = packets("clip.aac.json");
    let config = audio_config(&p, true);
    if !have(&config) {
        return;
    }
    let sounds = decode_audio(config, &p.chunks).expect("decoded");
    assert_eq!(sounds.len(), 48);
    assert_eq!(sounds.iter().map(|s| s.frames).sum::<u32>(), 49152);
    let times: Vec<i64> = sounds.iter().map(|s| s.timestamp).collect();
    assert_eq!(times, p.chunks.iter().map(|c| c.timestamp).collect::<Vec<_>>());
    assert!(sounds.iter().all(|s| (s.sample_rate, s.channels, s.frames) == (48000, 1, 1024)));
    assert!((rms(&sounds[1].planar) - 0.0874).abs() < 0.002, "{}", rms(&sounds[1].planar));
    assert!((sounds[1].planar[100] - -0.06318).abs() < 0.002, "{}", sounds[1].planar[100]);
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn opus_drops_its_pre_skip_like_chrome() {
    let p = packets("clip.opus.json");
    let config = audio_config(&p, true);
    if !have(&config) {
        return;
    }
    let sounds = decode_audio(config, &p.chunks).expect("decoded");
    assert_eq!(sounds.iter().map(|s| s.frames).sum::<u32>(), 48648);
    assert_eq!((sounds[0].timestamp, sounds[0].frames), (-500, 648));
    assert_eq!((sounds[1].timestamp, sounds[1].frames), (13000, 960), "a frame clock from the first chunk, as Chrome's");
    assert_eq!((sounds[13].timestamp, sounds[50].timestamp), (253000, 993000));
    assert!((rms(&sounds[0].planar) - 0.0887).abs() < 0.003, "{}", rms(&sounds[0].planar));
    assert!((rms(&sounds[1].planar) - 0.0880).abs() < 0.003, "{}", rms(&sounds[1].planar));
    let without = decode_audio(audio_config(&p, false), &p.chunks).expect("decoded without a description");
    assert_eq!(without.iter().map(|s| s.frames).sum::<u32>(), 48960, "no OpusHead, no pre-skip");
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn stereo_audio_keeps_its_channels_apart() {
    for (name, description) in [
        ("tone2.aac.json", true),
        ("tone2-he.json", true),
        ("tone2-hev2.json", true),
        ("tone2.opus.json", true),
        ("tone2.mp3.json", false),
        ("tone2.flac.json", true),
        ("tone2-24.flac.json", true),
    ] {
        let p = packets(name);
        let mut config = audio_config(&p, description);
        if let Config::AudioDecoder { codec, description: Some(d), .. } = &mut config
            && codec == "flac"
        {
            let mut wrapped = b"fLaC\x80\x00\x00\x22".to_vec();
            wrapped.extend(d.iter());
            *d = wrapped;
        }
        if !have(&config) {
            continue;
        }
        let sounds = decode_audio(config, &p.chunks).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(sounds.iter().all(|s| s.channels == 2 && s.sample_rate == 48000), "{name}");
        let (left, right) = (joined(&sounds, 0), joined(&sounds, 1));
        assert!(left.len() > 14000, "{name}: {} frames", left.len());
        assert!(rms(&left) > 0.06, "{name}: {}", rms(&left));
        assert!((frequency(&left, 48000) - 440.0).abs() < 15.0, "{name}: left {}", frequency(&left, 48000));
        assert!((frequency(&right, 48000) - 660.0).abs() < 15.0, "{name}: right {}", frequency(&right, 48000));
        assert!(sounds.windows(2).all(|w| w[0].timestamp < w[1].timestamp), "{name}");
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn aac_without_a_description_is_adts() {
    let p = packets("tone2.aac.json");
    let chunks: Vec<Chunk> = p
        .chunks
        .iter()
        .map(|c| {
            let mut data = acde::media::codec::bitstream::adts_header(&p.description, c.data.len()).expect("an ADTS header").to_vec();
            data.extend(&c.data);
            Chunk { data, ..c.clone() }
        })
        .collect();
    let config = audio_config(&p, false);
    if !have(&config) {
        return;
    }
    let sounds = decode_audio(config, &chunks).expect("decoded");
    assert_eq!(sounds.len(), p.chunks.len());
    assert!((frequency(&joined(&sounds, 1), 48000) - 660.0).abs() < 15.0);
}

#[test]
fn audio_decoders_answer_for_what_this_system_has() {
    let config = |codec: &str| Config::AudioDecoder { codec: codec.into(), sample_rate: 48000, channels: 2, description: None };
    assert!(!supported(&config("vorbis")), "no system Vorbis decoder");
    assert!(!supported(&config("flac")), "FLAC needs its STREAMINFO");
    if cfg!(target_os = "macos") {
        for codec in ["mp4a.40.2", "mp4a.67", "opus", "mp3"] {
            assert!(supported(&config(codec)), "{codec}");
        }
    }
    #[cfg(target_os = "linux")]
    {
        let plugin = |name: &str| gstreamer::init().is_ok() && gstreamer::ElementFactory::find(name).is_some();
        assert_eq!(supported(&config("opus")), plugin("opusdec"));
        assert_eq!(supported(&config("mp3")), ["mpg123audiodec", "avdec_mp3"].into_iter().any(plugin));
        assert_eq!(supported(&config("mp4a.40.2")), ["avdec_aac", "fdkaacdec"].into_iter().any(plugin), "faad is not used: it drops the first frame");
    }
    assert!(!supported(&Config::AudioDecoder { codec: "opus".into(), sample_rate: 48000, channels: 6, description: None }), "multichannel Opus");
    assert!(!supported(&config("mp4a.40.5")), "HE-AAC in ADTS (implicit SBR) is not supported");
    for (rate, channels) in [(0, 2), (48000, 0), (48000, 1000), (u32::MAX, 2)] {
        for codec in ["mp4a.40.2", "opus", "mp3"] {
            let odd = Config::AudioDecoder { codec: codec.into(), sample_rate: rate, channels, description: None };
            assert!(!supported(&odd), "{codec} at {rate} Hz with {channels} channels");
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn encode_video(config: Config, pictures: Vec<Picture>) -> Result<Vec<Encoded>, String> {
    let (tx, rx) = channel();
    let codec = Instance::start(config, Collect(tx))?;
    for picture in pictures {
        assert!(codec.push(Input::Picture(picture)));
    }
    assert!(codec.flush(1));
    let mut chunks = Vec::new();
    loop {
        match rx.recv_timeout(Duration::from_secs(20)).expect("the encoder answers") {
            Event::Output(Output::Encoded(e)) => chunks.push(e),
            Event::Output(other) => panic!("an encoder gave {other:?}"),
            Event::Flushed(1, result) => return result.map(|_| chunks),
            Event::Flushed(..) => panic!("another flush"),
            Event::Failed(message) => return Err(message),
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn hsl(hue: f32) -> [u8; 3] {
    let c = 0.8f32;
    let x = c * (1.0 - ((hue / 60.0) % 2.0 - 1.0).abs());
    let (r, g, b) = match (hue / 60.0) as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = 0.5 - c / 2.0;
    [r, g, b].map(|v| ((v + m) * 255.0).round() as u8)
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn scene(width: u32, height: u32, count: u32, key_at: Option<u32>) -> Vec<Picture> {
    (0..count)
        .map(|i| {
            let colour = hsl((i * 12 % 360) as f32);
            let mut rgba = Vec::with_capacity((width * height * 4) as usize);
            for y in 0..height {
                for x in 0..width {
                    let inside = (10 + i * 8..50 + i * 8).contains(&x) && (100..140).contains(&y);
                    rgba.extend(if inside { [255, 255, 255, 255] } else { [colour[0], colour[1], colour[2], 255] });
                }
            }
            Picture { width, height, rgba, timestamp: i64::from(i) * 33333, duration: Some(33333), key: key_at == Some(i) }
        })
        .collect()
}

fn encoder_config(codec: &str, width: u32, height: u32, annexb: bool) -> Config {
    Config::VideoEncoder { codec: codec.into(), width, height, bitrate: Some(1_000_000), constant: false, framerate: Some(30.0), realtime: false, annexb }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn h264_encodes_like_chrome_and_decodes_back() {
    let config = encoder_config("avc1.42001f", 320, 240, false);
    if !have(&config) {
        return;
    }
    let chunks = encode_video(config, scene(320, 240, 30, Some(15))).expect("encoded");
    assert_eq!(chunks.len(), 30);
    assert_eq!(chunks.iter().map(|c| c.chunk.timestamp).collect::<Vec<_>>(), (0..30).map(|i| i * 33333).collect::<Vec<_>>());
    assert!(chunks.iter().all(|c| c.chunk.duration == Some(33333)));
    let keys: Vec<usize> = chunks.iter().enumerate().filter(|(_, c)| c.chunk.key).map(|(i, _)| i).collect();
    #[cfg(target_os = "linux")]
    assert_eq!(keys, vec![0, 15], "the first frame and the one asked for, as Chrome");
    #[cfg(target_os = "macos")]
    {
        assert_eq!(keys.first(), Some(&0), "the first frame is a key frame");
        assert!(keys.contains(&15), "the requested frame is a key frame: {keys:?}");
        assert!(keys.len() < chunks.len(), "the encoder still produces delta frames");
    }
    let description = chunks[0].description.clone().expect("the first chunk carries the avcC");
    assert_eq!(&description[..2], &[1, 0x42], "an avcC for the Baseline profile");
    assert_eq!(chunks[0].coded, Some((320, 240)));
    assert!(chunks[1..].iter().all(|c| c.description.is_none()), "the description again only when it changes");
    let decoder = Config::VideoDecoder { codec: "avc1.42001f".into(), description: Some(description), coded: None, realtime: false };
    if !have(&decoder) {
        return;
    }
    #[cfg(target_os = "macos")]
    for &index in &keys {
        let key = &chunks[index].chunk;
        let seek = decode(decoder.clone(), std::slice::from_ref(key)).expect("each reported key frame starts a fresh decoder");
        assert_eq!(seek.len(), 1, "key frame {index}");
        assert_eq!(seek[0].timestamp, key.timestamp);
    }
    let pictures = decode(decoder, &chunks.iter().map(|c| c.chunk.clone()).collect::<Vec<_>>()).expect("decoded");
    assert_eq!(pictures.len(), 30);
    let first = scene(320, 240, 1, None).remove(0);
    let corner = |rgba: &[u8]| [u32::from(rgba[0]), u32::from(rgba[1]), u32::from(rgba[2])];
    assert!(near(corner(&pictures[0].rgba), corner(&first.rgba), 12), "{:?} vs {:?}", corner(&pictures[0].rgba), corner(&first.rgba));
    let white = ((120 * 320 + 30) * 4) as usize;
    assert!(pictures[0].rgba[white..white + 3].iter().all(|&v| v > 230), "{:?}", &pictures[0].rgba[white..white + 3]);
    if let Ok(dir) = std::env::var("ACDE_CODEC_DUMP") {
        let units: Vec<u8> = chunks.iter().flat_map(|c| c.chunk.data.clone()).collect();
        std::fs::write(format!("{dir}/scene.avc"), units).unwrap();
        std::fs::write(format!("{dir}/scene.avcc"), chunks[0].description.clone().unwrap()).unwrap();
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn annex_b_h264_carries_its_parameter_sets_in_band() {
    let config = encoder_config("avc1.640028", 320, 240, true);
    if !have(&config) {
        return;
    }
    let chunks = encode_video(config, scene(320, 240, 4, None)).expect("encoded");
    assert_eq!(chunks.len(), 4);
    assert!(chunks.iter().all(|c| c.description.is_none()));
    let first = &chunks[0].chunk;
    assert!(first.key && first.data.starts_with(&[0, 0, 0, 1]));
    let types: Vec<u8> = acde::media::codec::bitstream::annexb_units(&first.data).iter().map(|u| acde::media::codec::bitstream::h264_type(u)).collect();
    assert_eq!(&types[..2], &[7, 8], "SPS and PPS before the IDR: {types:?}");
    let decoder = Config::VideoDecoder { codec: "avc1.640028".into(), description: None, coded: None, realtime: false };
    if !have(&decoder) {
        return;
    }
    let pictures = decode(decoder, &chunks.iter().map(|c| c.chunk.clone()).collect::<Vec<_>>()).expect("decoded");
    assert_eq!(pictures.len(), 4);
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn hevc_encodes_with_an_hvcc() {
    let config = encoder_config("hvc1.1.6.L93.B0", 320, 240, false);
    if !supported(&config) {
        eprintln!("this Mac has no HEVC encoder; skipped");
        return;
    }
    let chunks = encode_video(config, scene(320, 240, 4, None)).expect("encoded");
    assert_eq!(chunks.len(), 4);
    assert!(chunks[0].chunk.key);
    let description = chunks[0].description.clone().expect("an hvcC");
    assert_eq!(description[0], 1);
    let pictures = decode(
        Config::VideoDecoder { codec: "hvc1.1.6.L93.B0".into(), description: Some(description), coded: None, realtime: false },
        &chunks.iter().map(|c| c.chunk.clone()).collect::<Vec<_>>(),
    )
    .expect("decoded");
    assert_eq!(pictures.len(), 4);
}

#[test]
fn video_encoders_answer_like_chrome() {
    let at = |codec: &str, w, h| supported(&encoder_config(codec, w, h, false));
    for codec in ["avc1.42001e", "avc1.42001f", "avc1.4d401f"] {
        assert!(!at(codec, 1920, 1080), "{codec}: its level is too low for 1080p");
    }
    assert!(!at("av01.0.04M.08", 640, 480), "no AV1 encoder on this system");
    assert!(!at("vp09.02.10.10", 640, 480), "10-bit VP9");
    assert!(!at("avc1.58001f", 640, 480), "the Extended profile");
    assert!(!at("avc1.640028", 0, 480));
    if cfg!(target_os = "macos") {
        let constant = Config::VideoEncoder {
            codec: "avc1.640028".into(),
            width: 640,
            height: 480,
            bitrate: Some(1_000_000),
            constant: true,
            framerate: Some(30.0),
            realtime: false,
            annexb: false,
        };
        assert!(supported(&constant), "VideoToolbox's ConstantBitRate");
        assert!(at("avc1.640028", 1920, 1080));
        assert!(at("avc1.42001f", 640, 480));
        assert!(!at("vp8", 640, 480), "no VP8 encoder");
        assert!(!at("vp09.00.10.08", 640, 480), "no VP9 encoder on this system");
    }
    #[cfg(target_os = "linux")]
    {
        let plugin = |name: &str| gstreamer::init().is_ok() && gstreamer::ElementFactory::find(name).is_some();
        assert_eq!(at("vp8", 640, 480), plugin("vp8enc"), "VP8 when libvpx's GStreamer plugin is there");
        assert_eq!(at("vp09.00.10.08", 640, 480), plugin("vp9enc"));
        assert_eq!(at("avc1.42001f", 640, 480), plugin("x264enc"), "H.264 only from x264");
        assert!(!at("avc1.42001f", 641, 480), "x264 takes even sizes only");
        assert!(!at("hvc1.1.6.L93.B0", 640, 480), "no HEVC encoder is used");
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn encode_audio(config: Config, sounds: Vec<Sound>) -> Result<Vec<Encoded>, String> {
    let (tx, rx) = channel();
    let codec = Instance::start(config, Collect(tx))?;
    for sound in sounds {
        assert!(codec.push(Input::Sound(sound)));
    }
    assert!(codec.flush(1));
    let mut chunks = Vec::new();
    loop {
        match rx.recv_timeout(Duration::from_secs(20)).expect("the encoder answers") {
            Event::Output(Output::Encoded(e)) => chunks.push(e),
            Event::Output(other) => panic!("an encoder gave {other:?}"),
            Event::Flushed(1, result) => return result.map(|_| chunks),
            Event::Flushed(..) => panic!("another flush"),
            Event::Failed(message) => return Err(message),
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn sine(rate: u32, channels: u32) -> Vec<Sound> {
    let per = rate / 100;
    (0..100)
        .map(|i| {
            let mut planar = Vec::with_capacity((per * channels) as usize);
            for c in 0..channels {
                let hz = if c == 0 { 440.0 } else { 660.0 };
                planar.extend((0..per).map(|n| 0.25 * (2.0 * std::f32::consts::PI * hz * (i * per + n) as f32 / rate as f32).sin()));
            }
            Sound { timestamp: 1000 + i64::from(i) * 10_000, sample_rate: rate, channels, frames: per, planar }
        })
        .collect()
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn aac_encoder(rate: u32, channels: u32, adts: bool) -> Config {
    Config::AudioEncoder { codec: "mp4a.40.2".into(), sample_rate: rate, channels, bitrate: Some(128_000), adts, frame_duration: None }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn aac_encodes_like_chrome_and_decodes_back() {
    for (rate, channels, asc) in [(48000, 1, vec![0x11, 0x88]), (44100, 2, vec![0x12, 0x10])] {
        let config = aac_encoder(rate, channels, false);
        if !have(&config) {
            continue;
        }
        let input: Vec<f32> = noise(rate, channels).iter().flat_map(|s| s.planar[..s.frames as usize].to_vec()).collect();
        let noisy = encode_audio(config.clone(), noise(rate, channels)).expect("encoded");
        let priming = delay(&input, &joined(&decode_back("mp4a.40.2", rate, channels, &noisy), 0));
        if cfg!(target_os = "macos") {
            assert_eq!(priming, 2112, "AudioToolbox's priming");
        }
        assert_eq!(noisy[0].priming, Some(priming as u32), "{rate}/{channels}: the encoder reports the delay measured on its output");
        assert!(noisy[1..].iter().all(|c| c.priming.is_none()));
        let packets = (rate as usize + priming as usize).div_ceil(1024);
        assert_eq!(noisy.len(), packets, "{rate}/{channels}: the priming ({priming}) and every input frame, without Chrome's one extra silent packet");
        let chunks = encode_audio(config, sine(rate, channels)).expect("encoded");
        assert_eq!(chunks.len(), packets);
        assert_eq!(chunks[0].description.as_deref(), Some(&asc[..]), "the AudioSpecificConfig Chrome gives");
        assert!(chunks[1..].iter().all(|c| c.description.is_none()));
        assert!(chunks.iter().all(|c| c.chunk.key));
        let expected: Vec<i64> = (0..packets as i64).map(|k| 1000 + k * 1024 * 1_000_000 / i64::from(rate)).collect();
        assert_eq!(chunks.iter().map(|c| c.chunk.timestamp).collect::<Vec<_>>(), expected);
        assert_eq!(chunks[1].chunk.duration, Some(expected[2] - expected[1]));
        let decoder = Config::AudioDecoder { codec: "mp4a.40.2".into(), sample_rate: rate, channels, description: Some(asc.clone()) };
        let sounds = decode_audio(decoder, &chunks.iter().map(|c| c.chunk.clone()).collect::<Vec<_>>()).expect("decoded");
        let left = joined(&sounds, 0);
        assert!((frequency(&left, rate) - 440.0).abs() < 10.0, "{}", frequency(&left, rate));
        assert!((rms(&left[8192..40000]) - 0.1768).abs() < 0.01, "{}", rms(&left[8192..40000]));
        let end = priming as usize + rate as usize;
        assert!(rms(&left[end - 256..end]) > 0.15, "the last input frames are all there");
        if channels == 2 {
            assert!((frequency(&joined(&sounds, 1), rate) - 660.0).abs() < 10.0);
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn adts_aac_has_no_description_and_frames_of_its_own() {
    let config = aac_encoder(48000, 2, true);
    if !have(&config) {
        return;
    }
    let chunks = encode_audio(config, sine(48000, 2)).expect("encoded");
    assert!(chunks.iter().all(|c| c.description.is_none()));
    assert!(chunks.iter().all(|c| acde::media::codec::bitstream::adts(&c.chunk.data).is_some_and(|f| f.length == c.chunk.data.len())));
    if let Ok(dir) = std::env::var("ACDE_CODEC_DUMP") {
        std::fs::write(format!("{dir}/sine.aac"), chunks.iter().flat_map(|c| c.chunk.data.clone()).collect::<Vec<u8>>()).unwrap();
    }
    let sounds = decode_audio(
        Config::AudioDecoder { codec: "mp4a.40.2".into(), sample_rate: 48000, channels: 2, description: None },
        &chunks.iter().map(|c| c.chunk.clone()).collect::<Vec<_>>(),
    )
    .expect("decoded as ADTS");
    assert!((frequency(&joined(&sounds, 1), 48000) - 660.0).abs() < 10.0);
}

#[test]
fn audio_encoders_answer_for_what_this_system_has() {
    let at = |codec: &str, rate, channels| {
        supported(&Config::AudioEncoder { codec: codec.into(), sample_rate: rate, channels, bitrate: None, adts: false, frame_duration: None })
    };
    for codec in ["mp3", "flac", "vorbis", "mp4a.40.5"] {
        assert!(!at(codec, 48000, 2), "{codec}");
    }
    if cfg!(target_os = "macos") {
        assert!(at("opus", 48000, 2));
    }
    assert!(!at("mp4a.40.2", 45000, 2), "not an AAC sample rate");
    assert!(!at("mp4a.40.2", 48000, 0));
    if cfg!(target_os = "macos") {
        assert!(at("mp4a.40.2", 48000, 2));
        assert!(at("mp4a.40.2", 44100, 1));
    }
    #[cfg(target_os = "linux")]
    {
        let plugin = |name: &str| gstreamer::init().is_ok() && gstreamer::ElementFactory::find(name).is_some();
        assert_eq!(at("opus", 48000, 2), plugin("opusenc"));
        assert_eq!(at("opus", 22050, 1), plugin("opusenc"), "resampled to 48 kHz first");
        assert_eq!(at("mp4a.40.2", 48000, 2), plugin("avenc_aac"), "AAC only from libav's encoder");
        assert!(!at("opus", 48000, 6), "multichannel Opus");
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn a_live_encoder_hands_on_chunks_without_a_flush() {
    let mut tried = 0;
    for codec in ["avc1.42001f", "vp8", "vp09.00.10.08"] {
        let config = encoder_config(codec, 320, 240, false);
        if !supported(&config) {
            continue;
        }
        tried += 1;
        let (tx, rx) = channel();
        let encoder = Instance::start(config, Collect(tx)).expect("started");
        for picture in scene(320, 240, 3, None) {
            assert!(encoder.push(Input::Picture(picture)));
        }
        let mut chunks = 0;
        let end = std::time::Instant::now() + Duration::from_secs(2);
        while chunks < 3 && std::time::Instant::now() < end {
            if let Ok(Event::Output(Output::Encoded(_))) = rx.recv_timeout(Duration::from_millis(50)) {
                chunks += 1;
            }
        }
        assert_eq!(chunks, 3, "{codec}: every frame's chunk arrives while no more frames come");
    }
    assert!(tried > 0, "no video encoder at all");
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn a_live_decoder_hands_on_frames_without_a_flush() {
    let mut tried = 0;
    for (name, held_back) in [("clip.h264.json", 2), ("blue96.vp9.json", 0)] {
        let p = packets(name);
        let config = Config::VideoDecoder {
            codec: p.codec.clone(),
            description: (!p.description.is_empty()).then(|| p.description.clone()),
            coded: None,
            realtime: true,
        };
        if !supported(&config) {
            continue;
        }
        tried += 1;
        let (tx, rx) = channel();
        let decoder = Instance::start(config, Collect(tx)).expect("started");
        for chunk in &p.chunks {
            assert!(decoder.push(Input::Chunk(chunk.clone())));
        }
        let mut pictures = 0;
        let end = std::time::Instant::now() + Duration::from_secs(2);
        while std::time::Instant::now() < end {
            if let Ok(Event::Output(Output::Picture(_))) = rx.recv_timeout(Duration::from_millis(50)) {
                pictures += 1;
            }
        }
        assert_eq!(pictures, p.chunks.len() - held_back, "{name}: all but what the stream's reorder window holds back until a flush");
    }
    assert!(tried > 0, "no video decoder at all");
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn a_stream_tagged_bt601_keeps_its_matrix() {
    let p = packets("clip601.h264.json");
    let config = Config::VideoDecoder { codec: p.codec.clone(), description: Some(p.description.clone()), coded: None, realtime: false };
    if !have(&config) {
        return;
    }
    let pictures = decode(config, &p.chunks).expect("decoded");
    assert_eq!(pictures.len(), 10);
    assert!(near(mean(&pictures[0].rgba), [48, 101, 201], 3), "ffmpeg's BT.601 colour: {:?}", mean(&pictures[0].rgba));
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn opus_encoder(rate: u32, channels: u32, frame_duration: Option<u32>) -> Config {
    Config::AudioEncoder { codec: "opus".into(), sample_rate: rate, channels, bitrate: Some(96_000), adts: false, frame_duration }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn lag(reference: &[f32], decoded: &[f32]) -> (i64, f32) {
    let window = &reference[4800..9600];
    (-1000i64..1000)
        .map(|offset| {
            let error = window
                .iter()
                .enumerate()
                .map(|(i, v)| {
                    let at = 4800 + i as i64 + offset;
                    let d = if at >= 0 && (at as usize) < decoded.len() { decoded[at as usize] } else { 0.0 };
                    (v - d) * (v - d)
                })
                .sum::<f32>()
                / window.len() as f32;
            (offset, error)
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .unwrap()
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn noise(rate: u32, channels: u32) -> Vec<Sound> {
    let per = rate / 100;
    let mut state = 12345u32;
    let mut next = move || {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        ((state >> 8) as f32 / (1u32 << 24) as f32 - 0.5) * 0.4
    };
    (0..100)
        .map(|i| {
            let mut frames: Vec<f32> = (0..per * channels).map(|_| next()).collect();
            let mut planar = vec![0.0; frames.len()];
            for f in 0..per as usize {
                for c in 0..channels as usize {
                    planar[c * per as usize + f] = frames[f * channels as usize + c];
                }
            }
            frames.clear();
            Sound { timestamp: 1000 + i64::from(i) * 10_000, sample_rate: rate, channels, frames: per, planar }
        })
        .collect()
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn delay(input: &[f32], decoded: &[f32]) -> i64 {
    let window = &input[9600..14400];
    (-200i64..3000)
        .map(|offset| {
            let products: f32 = window
                .iter()
                .enumerate()
                .map(|(i, v)| {
                    let at = 9600 + i as i64 + offset;
                    v * if at >= 0 && (at as usize) < decoded.len() { decoded[at as usize] } else { 0.0 }
                })
                .sum();
            (offset, products)
        })
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .unwrap()
        .0
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn click(rate: u32) -> Vec<Sound> {
    let per = rate / 100;
    (0..100)
        .map(|i| {
            let mut planar = vec![0.0f32; per as usize];
            if i == 50 {
                for (k, v) in planar.iter_mut().enumerate().take(8) {
                    *v = if k % 2 == 0 { 0.8 } else { -0.8 };
                }
            }
            Sound { timestamp: i64::from(i) * 10_000, sample_rate: rate, channels: 1, frames: per, planar }
        })
        .collect()
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn decode_back(codec: &str, rate: u32, channels: u32, chunks: &[Encoded]) -> Vec<Sound> {
    let config = Config::AudioDecoder { codec: codec.into(), sample_rate: rate, channels, description: chunks[0].description.clone() };
    decode_audio(config, &chunks.iter().map(|c| c.chunk.clone()).collect::<Vec<_>>()).expect("decoded")
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn opus_encodes_like_chrome() {
    if !have(&opus_encoder(48000, 2, None)) {
        return;
    }
    let chunks = encode_audio(opus_encoder(48000, 2, None), sine(48000, 2)).expect("encoded");
    assert_eq!(chunks.len(), 51, "as many packets as Chrome");
    assert_eq!(chunks[0].description.as_deref(), Some(&acde::media::codec::bitstream::opus_head_bytes(2, 312, 48000)[..]), "Chrome's OpusHead");
    assert_eq!(chunks.iter().map(|c| c.chunk.timestamp).collect::<Vec<_>>(), (0..51).map(|k| 1000 + k * 20_000).collect::<Vec<_>>());
    assert!(chunks.iter().all(|c| c.chunk.duration == Some(20_000) && c.chunk.key));
    assert_eq!(chunks[0].priming, Some(312), "the encoder's delay is the OpusHead's pre-skip");
    if let Ok(dir) = std::env::var("ACDE_CODEC_DUMP") {
        let packets: Vec<u8> = chunks.iter().flat_map(|c| [(c.chunk.data.len() as u32).to_be_bytes().to_vec(), c.chunk.data.clone()].concat()).collect();
        std::fs::write(format!("{dir}/sine.opus-packets"), packets).unwrap();
        std::fs::write(format!("{dir}/sine.opus-head"), chunks[0].description.clone().unwrap()).unwrap();
    }
    let sounds = decode_back("opus", 48000, 2, &chunks);
    assert!((frequency(&joined(&sounds, 0), 48000) - 440.0).abs() < 5.0);
    assert!((frequency(&joined(&sounds, 1), 48000) - 660.0).abs() < 5.0);
    let input: Vec<f32> = noise(48000, 1).iter().flat_map(|s| s.planar.clone()).collect();
    let chunks = encode_audio(opus_encoder(48000, 1, None), noise(48000, 1)).expect("encoded");
    assert_eq!(delay(&input, &joined(&decode_back("opus", 48000, 1, &chunks), 0)), 0, "the pre-skip in the OpusHead is the whole delay");
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn opus_takes_other_rates_and_frame_durations() {
    if !have(&opus_encoder(48000, 1, None)) {
        return;
    }
    for duration in [2_500, 10_000, 60_000] {
        let chunks = encode_audio(opus_encoder(48000, 1, Some(duration)), noise(48000, 1)).expect("encoded");
        let head = acde::media::codec::bitstream::opus_head(chunks[0].description.as_deref().expect("an OpusHead")).expect("an OpusHead");
        let packets = (48000 + head.pre_skip as usize).div_ceil(48 * duration as usize / 1000);
        assert_eq!((chunks.len(), chunks[1].chunk.duration), (packets, Some(i64::from(duration))), "every input frame after the pre-skip of {}", head.pre_skip);
    }
    for rate in [48000, 44100, 16000] {
        let chunks = encode_audio(opus_encoder(rate, 1, None), click(rate)).expect("encoded");
        assert_eq!(&chunks[0].description.as_ref().unwrap()[12..16], &rate.to_le_bytes(), "the input rate in the OpusHead");
        let decoded = joined(&decode_back("opus", rate, 1, &chunks), 0);
        let peak = decoded.iter().enumerate().max_by(|a, b| a.1.abs().total_cmp(&b.1.abs())).unwrap().0;
        assert!(peak.abs_diff(24000) <= 48, "{rate} Hz: the click half a second in lands at {peak} of 48 kHz output");
    }
    assert!(!supported(&opus_encoder(48000, 1, Some(30_000))), "not an Opus frame duration");
    assert!(!supported(&opus_encoder(48000, 6, None)), "multichannel Opus");
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn vp8_and_vp9_encode_and_decode_back() {
    for codec in ["vp8", "vp09.00.10.08"] {
        let config = encoder_config(codec, 320, 240, false);
        if !supported(&config) {
            eprintln!("{codec}: no encoder on this system; skipped");
            continue;
        }
        let chunks = encode_video(config, scene(320, 240, 30, Some(15))).expect("encoded");
        assert_eq!(chunks.len(), 30, "{codec}");
        assert_eq!(chunks.iter().map(|c| c.chunk.timestamp).collect::<Vec<_>>(), (0..30).map(|i| i * 33333).collect::<Vec<_>>());
        assert!(chunks.iter().all(|c| c.chunk.duration == Some(33333)));
        let keys: Vec<usize> = chunks.iter().enumerate().filter(|(_, c)| c.chunk.key).map(|(i, _)| i).collect();
        assert_eq!(keys, vec![0, 15], "{codec}: the first frame and the one asked for, as Chrome");
        assert!(chunks.iter().all(|c| c.description.is_none()), "{codec}: no description, as Chrome");
        assert_eq!(chunks[0].coded, Some((320, 240)));
        assert!(chunks[1..].iter().all(|c| c.coded.is_none()));
        let decoder = Config::VideoDecoder { codec: codec.into(), description: None, coded: None, realtime: false };
        let pictures = decode(decoder, &chunks.iter().map(|c| c.chunk.clone()).collect::<Vec<_>>()).expect("decoded");
        assert_eq!(pictures.len(), 30);
        let first = scene(320, 240, 1, None).remove(0);
        let corner = |rgba: &[u8]| [u32::from(rgba[0]), u32::from(rgba[1]), u32::from(rgba[2])];
        assert!(near(corner(&pictures[0].rgba), corner(&first.rgba), 12), "{codec}: {:?} vs {:?}", corner(&pictures[0].rgba), corner(&first.rgba));
        let white = ((120 * 320 + 30) * 4) as usize;
        assert!(pictures[0].rgba[white..white + 3].iter().all(|&v| v > 225), "{codec}: {:?}", &pictures[0].rgba[white..white + 3]);
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn in_batches(config: Config, batches: Vec<Vec<Input>>) -> Result<Vec<Vec<Output>>, String> {
    let (tx, rx) = channel();
    let codec = Instance::start(config, Collect(tx))?;
    let mut all = Vec::new();
    for (n, batch) in batches.into_iter().enumerate() {
        for input in batch {
            assert!(codec.push(input));
        }
        let id = n as u32 + 1;
        assert!(codec.flush(id));
        let mut outputs = Vec::new();
        loop {
            match rx.recv_timeout(Duration::from_secs(20)).expect("the codec answers") {
                Event::Output(output) => outputs.push(output),
                Event::Flushed(done, result) if done == id => {
                    result?;
                    break;
                }
                Event::Flushed(..) => panic!("another flush"),
                Event::Failed(message) => return Err(message),
            }
        }
        all.push(outputs);
    }
    Ok(all)
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn codecs_take_more_input_after_a_flush() {
    for name in ["blue96.vp9.json", "clip.h264.json"] {
        let p = packets(name);
        let config = Config::VideoDecoder {
            codec: p.codec.clone(),
            description: (!p.description.is_empty()).then(|| p.description.clone()),
            coded: None,
            realtime: false,
        };
        if !supported(&config) {
            continue;
        }
        let chunks = || p.chunks.iter().cloned().map(Input::Chunk).collect::<Vec<_>>();
        let batches = in_batches(config, vec![chunks(), chunks()]).expect("decoded twice");
        for outputs in &batches {
            let times: Vec<i64> = outputs.iter().map(|o| if let Output::Picture(p) = o { p.timestamp } else { panic!("{o:?}") }).collect();
            let mut expected: Vec<i64> = p.chunks.iter().map(|c| c.timestamp).collect();
            expected.sort();
            assert_eq!(times, expected, "{name}");
        }
    }
    for name in ["clip.opus.json", "clip.aac.json"] {
        let p = packets(name);
        let config = audio_config(&p, true);
        if !supported(&config) {
            continue;
        }
        let chunks = || p.chunks.iter().cloned().map(Input::Chunk).collect::<Vec<_>>();
        let batches = in_batches(config, vec![chunks(), chunks()]).expect("decoded twice");
        let frames = |outputs: &[Output]| outputs.iter().map(|o| if let Output::Sound(s) = o { s.frames } else { panic!("{o:?}") }).sum::<u32>();
        assert_eq!(frames(&batches[0]), frames(&batches[1]), "{name}: the same audio after a flush");
        let first = |outputs: &[Output]| if let Output::Sound(s) = &outputs[0] { s.timestamp } else { panic!() };
        assert_eq!(first(&batches[0]), first(&batches[1]), "{name}: the clock starts over at the first chunk");
    }
    for codec in ["avc1.42001f", "vp8", "vp09.00.10.08"] {
        let config = encoder_config(codec, 320, 240, false);
        if !supported(&config) {
            continue;
        }
        let frames = scene(320, 240, 10, None);
        let batches =
            in_batches(config, vec![frames[..5].iter().cloned().map(Input::Picture).collect(), frames[5..].iter().cloned().map(Input::Picture).collect()])
                .expect("encoded in two parts");
        let times: Vec<i64> = batches.iter().flatten().map(|o| if let Output::Encoded(e) = o { e.chunk.timestamp } else { panic!("{o:?}") }).collect();
        assert_eq!(times, (0..10).map(|i| i * 33333).collect::<Vec<_>>(), "{codec}");
        if cfg!(target_os = "linux") {
            let key = |o: &Output| if let Output::Encoded(e) = o { e.chunk.key } else { false };
            assert!(key(&batches[1][0]), "{codec}: GStreamer's encoders start over with a key frame after a flush");
        }
    }
    let opus = opus_encoder(48000, 2, None);
    if supported(&opus) {
        let sounds = sine(48000, 2);
        let batches =
            in_batches(opus, vec![sounds[..50].iter().cloned().map(Input::Sound).collect(), sounds[50..].iter().cloned().map(Input::Sound).collect()])
                .expect("encoded in two parts");
        let first = |outputs: &[Output]| if let Output::Encoded(e) = &outputs[0] { e.chunk.timestamp } else { panic!() };
        assert_eq!((first(&batches[0]), first(&batches[1])), (1000, 501_000), "each part's clock starts at its first input");
        assert!(batches.iter().all(|b| b.len() >= 25));
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn a_flat_colour_comes_back_from_every_video_encoder() {
    let colours = [[200u8, 60, 30], [30, 160, 90], [40, 70, 220], [235, 235, 235]];
    for codec in ["avc1.42001f", "vp8", "vp09.00.10.08"] {
        let config = encoder_config(codec, 64, 64, false);
        if !supported(&config) {
            continue;
        }
        let pictures: Vec<Picture> = colours
            .iter()
            .enumerate()
            .map(|(i, c)| Picture {
                width: 64,
                height: 64,
                rgba: [c[0], c[1], c[2], 255].repeat(64 * 64),
                timestamp: i as i64 * 33333,
                duration: Some(33333),
                key: true,
            })
            .collect();
        let chunks = encode_video(config, pictures).expect("encoded");
        let decoder = Config::VideoDecoder { codec: codec.into(), description: chunks[0].description.clone(), coded: None, realtime: false };
        if !have(&decoder) {
            continue;
        }
        let decoded = decode(decoder, &chunks.iter().map(|c| c.chunk.clone()).collect::<Vec<_>>()).expect("decoded");
        assert_eq!(decoded.len(), colours.len(), "{codec}: decoded frame count");
        for (i, (colour, picture)) in colours.iter().zip(&decoded).enumerate() {
            assert_eq!(picture.timestamp, i as i64 * 33333, "{codec}: frame {i}");
            let back = mean(&picture.rgba);
            eprintln!("{codec}: {colour:?} -> {back:?}");
            assert!(near(back, colour.map(u32::from), 2), "{codec}: {colour:?} came back as {back:?}");
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn chrome_vp8_decodes_in_chromes_colours() {
    let p = packets("chrome-flat.vp8.json");
    let config = Config::VideoDecoder { codec: p.codec.clone(), description: None, coded: None, realtime: false };
    if !supported(&config) {
        eprintln!("vp8: no decoder on this system; skipped");
        return;
    }
    let pictures = decode(config, &p.chunks).expect("decoded");
    let chrome = [[200, 60, 30], [30, 160, 89], [40, 70, 220], [235, 235, 235]];
    assert_eq!(pictures.len(), chrome.len());
    for (picture, colour) in pictures.iter().zip(chrome) {
        assert!(near(mean(&picture.rgba), colour, 2), "untagged VP8 is BT.709 in Chrome: {:?} vs {colour:?}", mean(&picture.rgba));
    }
}
