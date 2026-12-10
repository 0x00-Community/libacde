use encoding_rs::Encoding;

pub(super) const SNIFFED: usize = 1024;

const JAVASCRIPT: [&str; 16] = [
    "application/ecmascript",
    "application/javascript",
    "application/x-ecmascript",
    "application/x-javascript",
    "text/ecmascript",
    "text/javascript",
    "text/javascript1.0",
    "text/javascript1.1",
    "text/javascript1.2",
    "text/javascript1.3",
    "text/javascript1.4",
    "text/javascript1.5",
    "text/jscript",
    "text/livescript",
    "text/x-ecmascript",
    "text/x-javascript",
];

const NEVER_SNIFFED: [&str; 35] = [
    "application/gzip",
    "application/msexcel",
    "application/mspowerpoint",
    "application/msword",
    "application/msword-template",
    "application/pdf",
    "application/vnd.ces-quickpoint",
    "application/vnd.ces-quicksheet",
    "application/vnd.ces-quickword",
    "application/vnd.ms-excel",
    "application/vnd.ms-excel.sheet.macroenabled.12",
    "application/vnd.ms-powerpoint",
    "application/vnd.ms-powerpoint.presentation.macroenabled.12",
    "application/vnd.ms-word",
    "application/vnd.ms-word.document.12",
    "application/vnd.ms-word.document.macroenabled.12",
    "application/vnd.msword",
    "application/vnd.openxmlformats-officedocument.presentationml.presentation",
    "application/vnd.openxmlformats-officedocument.presentationml.template",
    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
    "application/vnd.openxmlformats-officedocument.spreadsheetml.template",
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
    "application/vnd.openxmlformats-officedocument.wordprocessingml.template",
    "application/vnd.presentation-openxml",
    "application/vnd.presentation-openxmlm",
    "application/vnd.spreadsheet-openxml",
    "application/vnd.wordprocessing-openxml",
    "application/x-gzip",
    "application/x-protobuf",
    "application/x-protobuffer",
    "application/zip",
    "multipart/byteranges",
    "multipart/signed",
    "text/event-stream",
    "text/csv",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Mime {
    essence: String,
    charset: Option<String>,
}

fn is_token(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}

fn http_trim(text: &str) -> &str {
    text.trim_matches([' ', '\t', '\r', '\n'])
}

fn split_values(joined: &str) -> Vec<String> {
    let mut values = Vec::new();
    let mut value = String::new();
    let mut quoted = false;
    let mut escaped = false;
    for c in joined.chars() {
        match c {
            _ if escaped => {
                escaped = false;
                value.push(c);
            }
            '\\' if quoted => {
                escaped = true;
                value.push(c);
            }
            '"' => {
                quoted = !quoted;
                value.push(c);
            }
            ',' if !quoted => values.push(http_trim(&std::mem::take(&mut value)).to_owned()),
            _ => value.push(c),
        }
    }
    values.push(http_trim(&value).to_owned());
    values
}

pub(super) fn joined(headers: &[(String, String)], name: &str) -> Option<String> {
    let values: Vec<&str> = headers.iter().filter(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str()).collect();
    (!values.is_empty()).then(|| values.join(", "))
}

fn parameter_value(text: &str) -> String {
    let Some(inner) = text.strip_prefix('"') else { return http_trim(text).to_owned() };
    let mut value = String::new();
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => break,
            '\\' => value.extend(chars.next()),
            _ => value.push(c),
        }
    }
    value
}

impl Mime {
    fn parse(value: &str) -> Option<Self> {
        let value = http_trim(value);
        let (kind, rest) = value.split_once('/')?;
        let (subtype, parameters) = rest.split_once(';').unwrap_or((rest, ""));
        let subtype = subtype.trim_end_matches([' ', '\t', '\r', '\n']);
        if !is_token(kind) || !is_token(subtype) {
            return None;
        }
        let charset = parameters.split(';').find_map(|parameter| {
            let (name, value) = parameter.split_once('=')?;
            http_trim(name).eq_ignore_ascii_case("charset").then(|| parameter_value(value.trim_start())).filter(|value| !value.is_empty())
        });
        Some(Self { essence: format!("{}/{}", kind.to_ascii_lowercase(), subtype.to_ascii_lowercase()), charset })
    }

    pub(super) fn of(headers: &[(String, String)]) -> Option<Self> {
        let mut found: Option<Self> = None;
        for value in split_values(&joined(headers, "content-type")?) {
            let Some(mut parsed) = Self::parse(&value).filter(|parsed| parsed.essence != "*/*") else { continue };
            if let Some(kept) = &found
                && kept.essence == parsed.essence
                && parsed.charset.is_none()
            {
                parsed.charset.clone_from(&kept.charset);
            }
            found = Some(parsed);
        }
        found
    }

    pub(super) fn essence(&self) -> &str {
        &self.essence
    }

    pub(super) fn encoding(&self) -> Option<&'static Encoding> {
        self.charset.as_deref().and_then(|label| Encoding::for_label(label.as_bytes()))
    }

    pub(super) fn is_javascript(&self) -> bool {
        JAVASCRIPT.contains(&self.essence.as_str())
    }

    fn subtype(&self) -> &str {
        self.essence.split_once('/').map_or("", |(_, subtype)| subtype)
    }

    fn is_safelisted(&self) -> bool {
        self.is_javascript() || self.essence == "text/css" || self.essence == "image/svg+xml"
    }

    fn is_blocklisted(&self) -> bool {
        let html = self.essence == "text/html";
        let json = self.essence == "application/json" || self.essence == "text/json" || self.subtype().ends_with("+json");
        let xml = self.essence == "application/xml" || self.essence == "text/xml" || self.subtype().ends_with("+xml");
        html || json || xml
    }

    fn is_never_sniffed(&self) -> bool {
        NEVER_SNIFFED.contains(&self.essence.as_str())
    }

    pub(super) fn is_media_or_image(&self) -> bool {
        ["audio/", "image/", "video/"].iter().any(|prefix| self.essence.starts_with(prefix))
    }

    fn is_audio_or_video(&self) -> bool {
        ["audio/", "video/"].iter().any(|prefix| self.essence.starts_with(prefix))
    }
}

pub(super) fn nosniff(headers: &[(String, String)]) -> bool {
    joined(headers, "x-content-type-options").is_some_and(|joined| split_values(&joined).first().is_some_and(|first| first.eq_ignore_ascii_case("nosniff")))
}

fn matches(bytes: &[u8], pattern: &[u8], mask: &[u8]) -> bool {
    bytes.len() >= pattern.len() && pattern.iter().zip(mask).zip(bytes).all(|((p, m), b)| b & m == *p)
}

fn exactly(bytes: &[u8], pattern: &[u8]) -> bool {
    bytes.starts_with(pattern)
}

fn is_image(bytes: &[u8]) -> bool {
    let riff = |kind: &[u8]| {
        let mut pattern = b"RIFF\0\0\0\0".to_vec();
        pattern.extend_from_slice(kind);
        let mut mask = vec![0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0];
        mask.extend(std::iter::repeat_n(0xff, kind.len()));
        matches(bytes, &pattern, &mask)
    };
    exactly(bytes, b"\0\0\x01\0")
        || exactly(bytes, b"\0\0\x02\0")
        || exactly(bytes, b"BM")
        || exactly(bytes, b"GIF87a")
        || exactly(bytes, b"GIF89a")
        || riff(b"WEBPVP")
        || exactly(bytes, b"\x89PNG\r\n\x1a\n")
        || exactly(bytes, b"\xff\xd8\xff")
        || is_avif(bytes)
}

fn is_avif(bytes: &[u8]) -> bool {
    bytes.get(4..8) == Some(b"ftyp") && matches!(bytes.get(8..12), Some(b"avif" | b"avis"))
}

fn is_mp4(bytes: &[u8]) -> bool {
    let Some(size) = bytes.get(..4).map(|head| u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize) else { return false };
    if bytes.len() < size || size % 4 != 0 || size < 12 || bytes.get(4..8) != Some(b"ftyp") {
        return false;
    }
    if bytes.get(8..11) == Some(b"mp4") {
        return true;
    }
    (16..size).step_by(4).any(|at| bytes.get(at..at + 3) == Some(b"mp4"))
}

fn is_webm(bytes: &[u8]) -> bool {
    if !exactly(bytes, b"\x1a\x45\xdf\xa3") {
        return false;
    }
    let mut at = 4;
    while at < bytes.len() && at < 38 {
        if bytes.get(at..at + 2) == Some(b"\x42\x82") {
            at += 2;
            let Some(&first) = bytes.get(at) else { return false };
            let size = (first.leading_zeros() as usize + 1).min(8);
            at += size;
            return bytes.get(at..at + 4) == Some(b"webm");
        }
        at += 1;
    }
    false
}

fn is_audio_or_video(bytes: &[u8]) -> bool {
    let mask = [0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff];
    matches(bytes, b"FORM\0\0\0\0AIFF", &mask)
        || exactly(bytes, b"ID3")
        || exactly(bytes, b"OggS\0")
        || exactly(bytes, b"MThd\0\0\0\x06")
        || matches(bytes, b"RIFF\0\0\0\0AVI ", &mask)
        || matches(bytes, b"RIFF\0\0\0\0WAVE", &mask)
        || is_mp4(bytes)
        || is_webm(bytes)
}

fn is_json(text: &str) -> bool {
    serde_json::from_str::<serde::de::IgnoredAny>(text).is_ok()
}

fn decoded(body: &[u8], mime: Option<&Mime>) -> String {
    mime.and_then(Mime::encoding).unwrap_or(encoding_rs::UTF_8).decode(body).0.into_owned()
}

fn parses_as_script(text: &str) -> bool {
    let allocator = oxc_allocator::Allocator::default();
    let parsed = oxc_parser::Parser::new(&allocator, text, oxc_span::SourceType::script()).parse();
    !parsed.fatal_error && parsed.diagnostics.is_empty()
}

pub(super) fn is_classic_script(body: &[u8], mime: Option<&Mime>) -> bool {
    let script = decoded(body, mime);
    let as_json = encoding_rs::UTF_8.decode(body).0;
    !is_json(&as_json) && !is_json(&script) && parses_as_script(&script)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ContentRange {
    pub(super) first: u64,
    pub(super) last: u64,
    pub(super) total: Option<u64>,
}

pub(super) fn content_range(headers: &[(String, String)]) -> Option<ContentRange> {
    let range = joined(headers, "content-range")?;
    let rest = range.trim().strip_prefix("bytes ")?;
    let (span, total) = rest.split_once('/')?;
    let (first, last) = span.split_once('-')?;
    let (first, last) = (first.trim().parse::<u64>().ok()?, last.trim().parse::<u64>().ok()?);
    let total = match total.trim() {
        "*" => None,
        total => Some(total.parse::<u64>().ok()?),
    };
    (first <= last && total.is_none_or(|total| last < total)).then_some(ContentRange { first, last, total })
}

fn is_partial_from_start(headers: &[(String, String)]) -> bool {
    content_range(headers).is_some_and(|range| range.first == 0)
}

pub(super) fn later_range(headers: &[(String, String)], first: Option<&str>) -> Verdict {
    let Some(mime) = Mime::of(headers) else { return Verdict::Allowed };
    if mime.is_blocklisted() || mime.essence == "text/plain" || mime.is_never_sniffed() || mime.is_safelisted() {
        return Verdict::Blocked("ORB: a later range of a media response with an HTML, JSON, XML, text, script or never sniffed MIME type");
    }
    if mime.is_audio_or_video() || first == Some(mime.essence()) {
        return Verdict::Allowed;
    }
    Verdict::Blocked("ORB: a later range of a media response with another MIME type than its first")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Verdict {
    Allowed,
    Blocked(&'static str),
    Wants(usize),
}

pub(super) struct Orb<'a> {
    pub(super) mime: Option<Mime>,
    nosniff: bool,
    status: u16,
    headers: &'a [(String, String)],
    media: bool,
}

impl<'a> Orb<'a> {
    pub(super) fn new(status: u16, headers: &'a [(String, String)], media: bool) -> Self {
        Self { mime: Mime::of(headers), nosniff: nosniff(headers), status, headers, media }
    }

    pub(super) fn nosniff(&self) -> bool {
        self.nosniff
    }

    pub(super) fn check(&self, body: &[u8], complete: bool) -> Verdict {
        let mime = self.mime.as_ref();
        if let Some(mime) = mime {
            if mime.is_safelisted() {
                return Verdict::Allowed;
            }
            if mime.is_never_sniffed() {
                return Verdict::Blocked("ORB: a MIME type that is never sniffed");
            }
            if self.status == 206 && mime.is_blocklisted() {
                return Verdict::Blocked("ORB: a partial HTML, JSON or XML response");
            }
            if self.nosniff && (mime.is_blocklisted() || mime.essence == "text/plain") {
                return Verdict::Blocked("ORB: nosniff with an HTML, JSON, XML or plain text MIME type");
            }
            if self.media && mime.is_audio_or_video() && !(self.status == 206 && !is_partial_from_start(self.headers)) {
                return Verdict::Allowed;
            }
        }
        if self.status == 206 && !is_partial_from_start(self.headers) {
            return Verdict::Blocked("ORB: a partial response that does not start at 0");
        }
        if !complete && body.len() < SNIFFED {
            return Verdict::Wants(SNIFFED);
        }
        let first = &body[..body.len().min(SNIFFED)];
        if is_audio_or_video(first) {
            return if self.media { Verdict::Allowed } else { Verdict::Blocked("ORB: audio or video outside a media element's request") };
        }
        if is_image(first) {
            return Verdict::Allowed;
        }
        if self.nosniff {
            return Verdict::Blocked("ORB: nosniff and no image signature");
        }
        if !(200..300).contains(&self.status) {
            return Verdict::Blocked("ORB: a status that is not ok");
        }
        let Some(mime) = mime else { return Verdict::Allowed };
        if mime.is_media_or_image() {
            return Verdict::Blocked("ORB: an image, audio or video MIME type without its signature");
        }
        if !complete {
            return Verdict::Wants(usize::MAX);
        }
        if !is_classic_script(body, Some(mime)) {
            return Verdict::Blocked("ORB: the body is JSON or does not parse as JavaScript");
        }
        Verdict::Allowed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect()
    }

    fn verdict(status: u16, list: &[(&str, &str)], body: &[u8]) -> Verdict {
        let headers = headers(list);
        Orb::new(status, &headers, false).check(body, true)
    }

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";

    #[test]
    fn mime_types_are_extracted_as_fetch_does() {
        let mime = |list: &[(&str, &str)]| Mime::of(&headers(list)).map(|m| (m.essence, m.charset));
        assert_eq!(mime(&[("Content-Type", "Text/HTML; Charset=\"latin1\"")]), Some(("text/html".into(), Some("latin1".into()))));
        assert_eq!(mime(&[("content-type", "text/plain;charset=gbk, text/plain")]), Some(("text/plain".into(), Some("gbk".into()))));
        assert_eq!(mime(&[("content-type", "text/plain, */*")]), Some(("text/plain".into(), None)));
        assert_eq!(mime(&[("content-type", "text/html"), ("content-type", "application/json")]).map(|m| m.0), Some("application/json".into()));
        assert_eq!(mime(&[("content-type", "nonsense")]), None);
        assert_eq!(mime(&[]), None);
        assert!(nosniff(&headers(&[("X-Content-Type-Options", "NoSniff, other")])));
        assert!(!nosniff(&headers(&[("x-content-type-options", "other, nosniff")])));
    }

    #[test]
    fn safelisted_and_never_sniffed_types_are_decided_by_their_header() {
        assert_eq!(verdict(200, &[("content-type", "text/javascript")], b"{\"a\":1}"), Verdict::Allowed);
        assert_eq!(verdict(404, &[("content-type", "text/css")], b"<html>"), Verdict::Allowed);
        assert_eq!(verdict(200, &[("content-type", "image/svg+xml")], b"<svg/>"), Verdict::Allowed);
        assert!(matches!(verdict(200, &[("content-type", "application/pdf")], b"%PDF"), Verdict::Blocked(_)));
        assert!(matches!(verdict(200, &[("content-type", "application/zip")], PNG), Verdict::Blocked(_)));
        assert!(matches!(verdict(200, &[("content-type", "text/csv")], b"a,b"), Verdict::Blocked(_)));
        assert!(matches!(verdict(200, &[("content-type", "text/plain"), ("x-content-type-options", "nosniff")], b"f()"), Verdict::Blocked(_)));
        assert!(matches!(verdict(200, &[("content-type", "application/json"), ("x-content-type-options", "nosniff")], b"{}"), Verdict::Blocked(_)));
    }

    #[test]
    fn images_pass_by_their_signature_and_documents_are_blocked() {
        assert_eq!(verdict(200, &[("content-type", "image/png")], PNG), Verdict::Allowed);
        assert_eq!(verdict(404, &[("content-type", "text/html")], PNG), Verdict::Allowed, "an image body passes whatever its header says");
        assert_eq!(verdict(200, &[], b"GIF89a....."), Verdict::Allowed);
        assert_eq!(verdict(200, &[("content-type", "image/avif")], b"\0\0\0\x1cftypavif\0\0\0\0"), Verdict::Allowed);
        assert!(matches!(verdict(200, &[("content-type", "image/png")], b"not an image"), Verdict::Blocked(_)));
        assert!(matches!(verdict(200, &[("content-type", "text/html")], b"<!doctype html><p>secret</p>"), Verdict::Blocked(_)));
        assert!(matches!(verdict(200, &[("content-type", "application/json")], b"{\"token\":\"secret\"}"), Verdict::Blocked(_)));
        assert!(matches!(verdict(200, &[("content-type", "text/plain")], b"[1, 2, 3]"), Verdict::Blocked(_)), "JSON is blocked");
        assert!(matches!(verdict(200, &[("content-type", "application/xml")], b"<a>secret</a>"), Verdict::Blocked(_)));
        assert!(matches!(verdict(200, &[("content-type", "text/plain")], b"secret words in plain text"), Verdict::Blocked(_)));
        assert!(matches!(verdict(200, &[], b"ID3\x03\0\0\0\0"), Verdict::Blocked(_)), "media needs a media element's request");
        assert!(matches!(verdict(200, &[("x-content-type-options", "nosniff")], b"f()"), Verdict::Blocked(_)));
    }

    #[test]
    fn a_media_element_s_request_takes_audio_and_video_and_nothing_else() {
        let media = |status: u16, list: &[(&str, &str)], body: &[u8]| Orb::new(status, &headers(list), true).check(body, true);
        let mp4 = b"\0\0\0\x18ftypmp42\0\0\0\0mp41isom";
        assert_eq!(media(200, &[("content-type", "video/mp4")], mp4), Verdict::Allowed);
        assert_eq!(media(200, &[], mp4), Verdict::Allowed, "by its signature");
        assert_eq!(media(200, &[("content-type", "audio/mpeg")], b"\xff\xfb\x90\x64"), Verdict::Allowed, "by its MIME type");
        assert_eq!(media(206, &[("content-type", "video/mp4"), ("content-range", "bytes 0-10/100")], mp4), Verdict::Allowed);
        assert!(matches!(media(206, &[("content-type", "video/mp4"), ("content-range", "bytes 10-20/100")], mp4), Verdict::Blocked(_)));
        assert!(matches!(media(200, &[("content-type", "text/html")], b"<!doctype html><p>secret</p>"), Verdict::Blocked(_)));
        assert!(matches!(media(200, &[("content-type", "application/json")], b"{\"token\":\"secret\"}"), Verdict::Blocked(_)));
        assert!(matches!(media(200, &[("content-type", "text/plain")], b"[1, 2, 3]"), Verdict::Blocked(_)));
        assert!(matches!(verdict(200, &[("content-type", "video/mp4")], mp4), Verdict::Blocked(_)), "not for an image or a script");
    }

    #[test]
    fn a_body_that_parses_as_a_script_and_not_as_json_passes() {
        assert_eq!(verdict(200, &[("content-type", "text/plain")], b"window.lib = function () { return 1 }"), Verdict::Allowed);
        assert_eq!(verdict(200, &[("content-type", "application/octet-stream")], b"var a = 1;"), Verdict::Allowed);
        assert_eq!(verdict(200, &[], b"<!doctype html>"), Verdict::Allowed, "no MIME type and no image: allowed, as the standard says");
        assert!(matches!(verdict(500, &[("content-type", "text/plain")], b"f()"), Verdict::Blocked(_)));
        let headers = headers(&[("content-type", "text/plain")]);
        let orb = Orb::new(200, &headers, false);
        assert_eq!(orb.check(b"var a", false), Verdict::Wants(SNIFFED));
        assert_eq!(orb.check(&[b' '; SNIFFED], false), Verdict::Wants(usize::MAX));
    }

    fn utf16le(text: &str, bom: bool) -> Vec<u8> {
        let mut bytes = if bom { vec![0xff, 0xfe] } else { Vec::new() };
        bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        bytes
    }

    #[test]
    fn json_is_found_whichever_way_the_body_is_decoded() {
        let list = "[\"J8PROBE\", 1]";
        assert!(matches!(verdict(200, &[("content-type", "text/plain")], &utf16le(list, true)), Verdict::Blocked(_)), "a UTF-16 BOM");
        assert!(matches!(verdict(200, &[("content-type", "text/plain; charset=utf-16le")], &utf16le(list, false)), Verdict::Blocked(_)), "a declared charset");
        assert!(matches!(verdict(200, &[("content-type", "text/plain")], &[b"\xef\xbb\xbf", list.as_bytes()].concat()), Verdict::Blocked(_)), "a UTF-8 BOM");
        assert_eq!(verdict(200, &[("content-type", "text/plain; charset=utf-16le")], &utf16le("window.a = [1]", false)), Verdict::Allowed);
    }

    #[test]
    fn partial_responses_must_start_at_the_first_byte() {
        assert!(matches!(verdict(206, &[("content-type", "text/html")], PNG), Verdict::Blocked(_)));
        assert!(matches!(verdict(206, &[("content-range", "bytes 10-20/100")], PNG), Verdict::Blocked(_)));
        assert_eq!(verdict(206, &[("content-range", "bytes 0-10/100")], PNG), Verdict::Allowed);
    }

    #[test]
    fn media_signatures_are_recognised() {
        assert!(is_mp4(b"\0\0\0\x18ftypmp42\0\0\0\0mp41isom"));
        assert!(is_mp4(b"\0\0\0\x14ftypisom\0\0\0\0mp41"));
        assert!(!is_mp4(b"\0\0\0\x1cftypavif\0\0\0\0avifmif1"));
        assert!(is_webm(b"\x1a\x45\xdf\xa3\x9f\x42\x86\x81\x01\x42\x82\x84webm"));
        assert!(is_audio_or_video(b"RIFF\x24\0\0\0WAVEfmt "));
        assert!(is_audio_or_video(b"OggS\0\x02"));
    }
}
