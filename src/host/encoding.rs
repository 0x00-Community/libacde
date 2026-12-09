use std::cell::RefCell;

use encoding_rs::{CoderResult, Decoder, DecoderResult, Encoding};

use crate::host::binding::{ArgBytes, ByteSource, Error, ErrorKind, Slab, Value};

struct Stream {
    decoder: Decoder,
    fatal: bool,
}

crate::host::realm::realm_local! {
    static STREAMS: RefCell<Slab<Stream>> = RefCell::new(Slab::default());
}

fn encoding_name(label: &str) -> Option<String> {
    Encoding::for_label_no_replacement(label.as_bytes()).map(|encoding| encoding.name().to_ascii_lowercase())
}

fn new_decoder(encoding: &'static Encoding, ignore_bom: bool) -> Decoder {
    match ignore_bom {
        true => encoding.new_decoder_without_bom_handling(),
        false => encoding.new_decoder_with_bom_removal(),
    }
}

enum Fed {
    Done,
    Malformed,
    Full(usize),
}

fn feed_into(decoder: &mut Decoder, bytes: &[u8], last: bool, fatal: bool, out: &mut String) -> Fed {
    match fatal {
        true => match decoder.decode_to_string_without_replacement(bytes, out, last) {
            (DecoderResult::InputEmpty, _) => Fed::Done,
            (DecoderResult::Malformed(..), _) => Fed::Malformed,
            (DecoderResult::OutputFull, read) => Fed::Full(read),
        },
        false => match decoder.decode_to_string(bytes, out, last) {
            (CoderResult::InputEmpty, _, _) => Fed::Done,
            (CoderResult::OutputFull, read, _) => Fed::Full(read),
        },
    }
}

fn feed(decoder: &mut Decoder, source: &mut dyn ByteSource, last: bool, fatal: bool, what: &str) -> Result<Option<String>, Error> {
    let len = source.size().ok_or_else(|| not_bytes(what))?;
    let mut out = String::new();
    let mut done = 0;
    loop {
        let rest = len.saturating_sub(done);
        let room = decoder.max_utf8_buffer_length_without_replacement(rest).unwrap_or(rest).max(4);
        if !source.reserve(room) || out.try_reserve_exact(room).is_err() {
            return Err(too_long(what));
        }
        let mut fed = Fed::Done;
        source.with(&mut |bytes| fed = feed_into(decoder, bytes.get(done..).unwrap_or_default(), last, fatal, &mut out));
        match fed {
            Fed::Done => return Ok(Some(out)),
            Fed::Malformed => return Ok(None),
            Fed::Full(read) => done += read,
        }
    }
}

fn decode_once(label: &str, source: &mut dyn ByteSource, fatal: bool, ignore_bom: bool) -> Result<Option<String>, Error> {
    let encoding = Encoding::for_label(if label.is_empty() { b"utf-8" } else { label.as_bytes() }).ok_or_else(|| invalid_label(label))?;
    feed(&mut new_decoder(encoding, ignore_bom), source, true, fatal, "decode")
}

fn too_long(what: &str) -> Error {
    Error::new(ErrorKind::Range, format!("{what}: the decoded text does not fit in memory"))
}

fn invalid_label(label: &str) -> Error {
    Error::new(ErrorKind::Range, format!("The encoding label provided ('{label}') is invalid."))
}

fn invalid_data() -> Error {
    Error::new(ErrorKind::Type, "The encoded data was not valid.")
}

fn not_bytes(what: &str) -> Error {
    Error::new(ErrorKind::Type, format!("{what}: not an ArrayBuffer or a view"))
}

fn decode(label: &str, source: &mut dyn ByteSource, fatal: bool, ignore_bom: bool) -> Result<String, Error> {
    decode_once(label, source, fatal, ignore_bom)?.ok_or_else(invalid_data)
}

fn open(label: &str, fatal: bool, ignore_bom: bool) -> Result<u32, Error> {
    let encoding = Encoding::for_label_no_replacement(label.as_bytes()).ok_or_else(|| invalid_label(label))?;
    let stream = Stream { decoder: new_decoder(encoding, ignore_bom), fatal };
    Ok(STREAMS.with(|s| s.borrow_mut().add(stream)))
}

fn chunk(id: u32, source: &mut dyn ByteSource, last: bool) -> Result<String, Error> {
    let mut stream = STREAMS.with(|s| s.borrow_mut().remove(&id)).ok_or_else(|| Error::new(ErrorKind::Type, "decodeChunk: no such decoder"))?;
    let out = feed(&mut stream.decoder, source, last, stream.fatal, "decodeChunk");
    if !last && !matches!(out, Ok(None)) {
        STREAMS.with(|s| s.borrow_mut().insert(id, stream));
    }
    out?.ok_or_else(invalid_data)
}

fn close(id: u32) {
    _ = STREAMS.with(|s| s.borrow_mut().remove(&id));
}

crate::host::binding::natives! { pub(crate) ENCODING:
    "encodingName" => fn name_native(args) { Ok(encoding_name(&args.string(0)).map_or(Value::Null, Value::from)) }
    "decode" => fn decode_native(args) {
        let (label, fatal, ignore_bom) = (args.string(1), args.bool(2), args.bool(3));
        decode(&label, &mut ArgBytes { args, at: 0 }, fatal, ignore_bom).map(Value::from)
    }
    "openDecoder" => fn open_native(args) { open(&args.string(0), args.bool(1), args.bool(2)).map(Value::from) }
    "decodeChunk" => fn chunk_native(args) {
        let (id, last) = (args.u32(0), args.bool(2));
        chunk(id, &mut ArgBytes { args, at: 1 }, last).map(Value::from)
    }
    "closeDecoder" => fn close_native(args) {
        close(args.u32(0));
        Ok(Value::Undefined)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::binding::GivenBytes;

    const SAMPLES: &[(&str, &[u8], &str)] = &[
        ("gb18030", &[0xc4, 0xe3, 0xba, 0xc3, 0x81, 0x30, 0x81, 0x30], "你好\u{80}"),
        ("gbk", &[0xc4, 0xe3, 0xba, 0xc3], "你好"),
        ("big5", &[0xa4, 0xa4, 0xa4, 0xe5], "中文"),
        ("shift_jis", &[0x93, 0xfa, 0x96, 0x7b], "日本"),
        ("euc-kr", &[0xc7, 0xd1, 0xb1, 0xb9], "한국"),
        ("euc-jp", &[0xc6, 0xfc, 0xcb, 0xdc], "日本"),
        ("iso-2022-jp", &[0x1b, 0x24, 0x42, 0x46, 0x7c, 0x4b, 0x5c, 0x1b, 0x28, 0x42], "日本"),
        ("windows-1250", &[0xe8], "č"),
        ("windows-1251", &[0xcf, 0xf0, 0xe8, 0xe2, 0xe5, 0xf2], "Привет"),
        ("windows-1252", &[0x80], "€"),
        ("windows-1253", &[0xe1], "α"),
        ("utf-16be", &[0x4f, 0x60, 0x59, 0x7d], "你好"),
    ];

    #[test]
    fn every_listed_encoding_decodes_its_sample() {
        for &(label, bytes, text) in SAMPLES {
            assert_eq!(encoding_name(label).as_deref(), Some(label), "{label} is its own name");
            assert_eq!(decode_once(label, &mut GivenBytes(bytes), true, false).ok(), Some(Some(text.to_owned())), "{label}");
        }
    }

    #[test]
    fn labels_resolve_like_browsers() {
        for (label, name) in [("GBK ", "gbk"), ("x-gbk", "gbk"), ("sjis", "shift_jis"), ("ks_c_5601-1987", "euc-kr"), ("cp1251", "windows-1251")] {
            assert_eq!(encoding_name(label).as_deref(), Some(name), "{label}");
        }
        for (label, name) in [("latin1", "windows-1252"), ("ascii", "windows-1252"), ("utf-16", "utf-16le"), ("unicode-1-1-utf-8", "utf-8")] {
            assert_eq!(encoding_name(label).as_deref(), Some(name), "{label}");
        }
        for label in ["", "cp936", "nope", "iso-2022-kr", "replacement"] {
            assert_eq!(encoding_name(label), None, "{label:?} is a RangeError");
        }
    }

    #[test]
    fn a_stream_keeps_a_character_split_across_chunks() {
        for &(label, bytes, text) in SAMPLES {
            let encoding = Encoding::for_label(label.as_bytes()).expect("label");
            for cut in 0..=bytes.len() {
                let mut decoder = new_decoder(encoding, false);
                let head = feed(&mut decoder, &mut GivenBytes(&bytes[..cut]), false, true, "head").ok().flatten().expect("head");
                let tail = feed(&mut decoder, &mut GivenBytes(&bytes[cut..]), true, true, "tail").ok().flatten().expect("tail");
                assert_eq!(head + &tail, text, "{label} cut at {cut}");
            }
        }
    }

    #[test]
    fn an_opened_decoder_streams_until_the_last_chunk() {
        let id = open("gbk", true, false).expect("opens");
        assert_eq!(chunk(id, &mut GivenBytes(&[0xc4, 0xe3, 0xba]), false).expect("head"), "你");
        assert_eq!(chunk(id, &mut GivenBytes(&[0xc3]), true).expect("tail"), "好");
        assert!(chunk(id, &mut GivenBytes(&[]), true).is_err(), "the last chunk closes it");
        assert!(open("replacement", false, false).is_err());
    }

    #[test]
    fn fatal_rejects_and_replacement_substitutes() {
        let truncated = &[0xc4, 0xe3, 0xba];
        assert_eq!(decode_once("gbk", &mut GivenBytes(truncated), true, false).ok(), Some(None));
        assert_eq!(decode_once("gbk", &mut GivenBytes(truncated), false, false).ok(), Some(Some("你\u{fffd}".to_owned())));
        assert!(decode_once("nope", &mut GivenBytes(truncated), false, false).is_err());
    }

    #[test]
    fn the_bom_is_removed_unless_ignored() {
        let bytes = &[0xef, 0xbb, 0xbf, b'a'];
        assert_eq!(decode_once("utf-8", &mut GivenBytes(bytes), false, false).ok(), Some(Some("a".to_owned())));
        assert_eq!(decode_once("utf-8", &mut GivenBytes(bytes), false, true).ok(), Some(Some("\u{feff}a".to_owned())));
    }
}
