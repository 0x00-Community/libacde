use std::sync::mpsc::{Sender, channel};
use std::time::Duration;

use acde::media::codec::{Chunk, Config, Input, Instance, Output, Sink, supported};

struct Packets {
    codec: String,
    width: u32,
    height: u32,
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
        width: json["width"].as_u64().unwrap() as u32,
        height: json["height"].as_u64().unwrap() as u32,
        description: hex(json["description"].as_str().unwrap_or("")),
        chunks,
    }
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

fn mean(rgba: &[u8]) -> [u32; 3] {
    let n = (rgba.len() / 4) as u32;
    let mut sum = [0u32; 3];
    for px in rgba.chunks_exact(4) {
        for c in 0..3 {
            sum[c] += u32::from(px[c]);
        }
    }
    sum.map(|s| s / n)
}

fn near(a: [u32; 3], b: [u32; 3], tolerance: u32) -> bool {
    a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= tolerance)
}

#[cfg(target_os = "macos")]
#[test]
fn h264_with_b_frames_decodes_in_presentation_order() {
    let p = packets("clip.h264.json");
    let config = Config::VideoDecoder { codec: p.codec.clone(), description: Some(p.description.clone()), coded: Some((p.width, p.height)) };
    assert!(supported(&config));
    let pictures = decode(config, &p.chunks).expect("decoded");
    let times: Vec<i64> = pictures.iter().map(|p| p.timestamp).collect();
    assert_eq!(times, (0..10).map(|i| i * 100_000).collect::<Vec<_>>(), "presentation order, every frame");
    for picture in &pictures {
        assert_eq!((picture.width, picture.height, picture.rgba.len()), (64, 48, 64 * 48 * 4));
        assert!(near(mean(&picture.rgba), [44, 103, 208], 16), "{:?}", mean(&picture.rgba));
        assert_eq!(picture.duration, Some(100_000));
    }
}

#[cfg(target_os = "macos")]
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
    let pictures = decode(Config::VideoDecoder { codec: p.codec, description: None, coded: None }, &chunks).expect("decoded");
    assert_eq!(pictures.len(), 10);
    assert!(pictures.windows(2).all(|w| w[0].timestamp < w[1].timestamp));
}

#[cfg(target_os = "macos")]
#[test]
fn vp9_decodes_from_its_codec_string() {
    let p = packets("blue96.vp9.json");
    let config = Config::VideoDecoder { codec: p.codec.clone(), description: None, coded: None };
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
    let config = Config::VideoDecoder { codec: p.codec.clone(), description: None, coded: Some((64, 48)) };
    let bigger = Config::VideoDecoder { codec: p.codec.clone(), description: None, coded: Some((96, 72)) };
    if !supported(&bigger) {
        return;
    }
    assert!(!supported(&config));
    let error = decode(Config::VideoDecoder { codec: p.codec, description: None, coded: None }, &p.chunks).expect_err("refused");
    assert!(error.contains("could not start"), "{error}");
}

#[test]
fn a_first_chunk_that_is_not_a_key_frame_is_an_error() {
    let p = packets("clip.h264.json");
    let config = Config::VideoDecoder { codec: p.codec.clone(), description: Some(p.description.clone()), coded: None };
    if !supported(&config) {
        return;
    }
    let error = decode(config, &p.chunks[1..]).expect_err("refused");
    assert!(error.contains("key frame"), "{error}");
}

#[test]
fn unknown_and_mismatched_configs_are_unsupported() {
    assert!(!supported(&Config::VideoDecoder { codec: "avc1".into(), description: None, coded: None }));
    assert!(!supported(&Config::VideoDecoder { codec: "opus".into(), description: None, coded: None }), "an audio codec in a video decoder");
    assert!(!supported(&Config::AudioDecoder { codec: "vp8".into(), sample_rate: 48000, channels: 2, description: None }));
}

#[test]
fn closing_a_codec_ends_its_thread_while_the_page_is_not_reading() {
    struct Stuck(std::sync::Arc<std::sync::atomic::AtomicBool>, Sender<()>);
    impl Sink for Stuck {
        fn output(&mut self, _: Output) -> bool {
            while !self.0.load(std::sync::atomic::Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(5));
            }
            false
        }
        fn flushed(&mut self, _: u32, _: Result<(), String>) {}
        fn failed(&mut self, _: String) {}
    }
    impl Drop for Stuck {
        fn drop(&mut self) {
            _ = self.1.send(());
        }
    }
    let p = packets("clip.h264.json");
    let config = Config::VideoDecoder { codec: p.codec.clone(), description: Some(p.description.clone()), coded: None };
    if !supported(&config) {
        return;
    }
    let (done, ended) = channel();
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let codec = Instance::start(config, Stuck(stop.clone(), done)).expect("started");
    for chunk in &p.chunks {
        codec.push(Input::Chunk(chunk.clone()));
    }
    codec.flush(1);
    std::thread::sleep(Duration::from_millis(100));
    let flag = codec.stopping();
    drop(codec);
    assert!(flag.load(std::sync::atomic::Ordering::SeqCst));
    stop.store(true, std::sync::atomic::Ordering::SeqCst);
    ended.recv_timeout(Duration::from_secs(5)).expect("the codec thread ended and dropped its sink");
}
