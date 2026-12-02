use std::collections::HashSet;
use std::fmt;
use std::ops::Range;

use base64::Engine;
use sourcemap::{DecodedMap, SourceMap, SourceMapBuilder};

#[derive(Default)]
pub(super) struct Rendered {
    pub(super) text: String,
    spans: Vec<Span>,
}

#[derive(Clone)]
struct Span {
    source: Range<usize>,
    generated: usize,
}

impl fmt::Write for Rendered {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        self.text.push_str(text);
        Ok(())
    }
}

impl Rendered {
    pub fn raw(&mut self, text: &str) {
        self.text.push_str(text);
    }

    pub fn copy(&mut self, source: &str, range: Range<usize>) {
        if range.is_empty() {
            return;
        }
        let generated = self.text.len();
        self.text.push_str(&source[range.clone()]);
        self.spans.push(Span { source: range, generated });
    }

    pub fn positions(&self, source: &str) -> Positions {
        Positions { input: Lines::new(source), output: Lines::new(&self.text), spans: self.spans.clone() }
    }

    pub fn finish(mut self, url: &str, source: &str, original: Option<&SourceMap>) -> String {
        let mut builder = SourceMapBuilder::new(None);
        let input = Lines::new(source);
        let output = Lines::new(&self.text);

        for (index, span) in self.spans.iter().enumerate() {
            let end = span.generated + span.source.len();
            if end < self.text.len()
                && self.spans.get(index + 1).is_none_or(|next| next.generated > end)
                && let Some((line, column)) = output.position(end)
            {
                builder.add(line, column, 0, 0, None, None, false);
            }
        }

        if let Some(original) = original {
            let mut included = HashSet::new();
            for token in original.tokens() {
                let Some(offset) = input.offset(source, token.get_dst_line(), token.get_dst_col()) else { continue };
                let index = self.spans.partition_point(|span| span.source.end <= offset);
                let Some(span) = self.spans.get(index).filter(|span| span.source.contains(&offset)) else { continue };
                let Some((line, column)) = output.position(span.generated + offset - span.source.start) else { continue };
                let mapped = builder.add(line, column, token.get_src_line(), token.get_src_col(), token.get_source(), token.get_name(), token.is_range());
                if token.has_source() && included.insert(token.get_src_id()) {
                    builder.set_source_contents(mapped.src_id, original.get_source_contents(token.get_src_id()));
                    if original.ignore_list().any(|source| *source == token.get_src_id()) {
                        builder.add_to_ignore_list(mapped.src_id);
                    }
                }
            }
        } else {
            let id = builder.add_source(url);
            builder.set_source_contents(id, Some(source));
            for span in &self.spans {
                let mut boundary = true;
                for (offset, character) in source[span.source.clone()].char_indices() {
                    let separator = character.is_whitespace() || !character.is_alphanumeric() && character != '_' && character != '$';
                    if boundary || separator && !character.is_whitespace() {
                        let source_offset = span.source.start + offset;
                        if let (Some((line, column)), Some((src_line, src_col))) = (output.position(span.generated + offset), input.position(source_offset)) {
                            builder.add(line, column, src_line, src_col, Some(url), None, false);
                        }
                    }
                    boundary = separator;
                }
            }
        }

        let mut json = Vec::new();
        if builder.into_sourcemap().to_writer(&mut json).is_ok() {
            self.text.push_str("\n//# sourceMappingURL=data:application/json;base64,");
            base64::engine::general_purpose::STANDARD.encode_string(json, &mut self.text);
        }
        self.text
    }
}

pub(super) fn original(url: &str, source: &str) -> Option<SourceMap> {
    let directive = source.trim_end().lines().last()?.trim_start();
    let address = directive.strip_prefix("//# sourceMappingURL=").or_else(|| directive.strip_prefix("//@ sourceMappingURL="))?.trim();
    let script = url::Url::parse(url).ok()?;
    let (map_url, bytes) = if address.starts_with("data:") {
        let (bytes, _) = data_url::DataUrl::process(address).ok()?.decode_to_vec().ok()?;
        (script, bytes)
    } else {
        let map = script.join(address).ok()?;
        if map.scheme() != script.scheme() || map.host_str() != script.host_str() || map.port_or_known_default() != script.port_or_known_default() {
            return None;
        }
        let bytes = crate::host::modules::load_source_map(map.as_str())?.into_bytes();
        (map, bytes)
    };
    let map = match sourcemap::decode_slice(&bytes).ok()? {
        DecodedMap::Regular(map) => map,
        DecodedMap::Index(index) => index.flatten().ok()?,
        DecodedMap::Hermes(_) => return None,
    };
    let mut rebased = SourceMapBuilder::new(None);
    let sources = map.sources().map(|source| map_url.join(source).map_or_else(|_| source.to_owned(), String::from)).collect::<Vec<_>>();
    for (id, source) in sources.iter().enumerate() {
        let new = rebased.add_source(source);
        rebased.set_source_contents(new, map.get_source_contents(id as u32));
        if map.ignore_list().any(|ignored| *ignored == id as u32) {
            rebased.add_to_ignore_list(new);
        }
    }
    for token in map.tokens() {
        let source = sources.get(token.get_src_id() as usize).map(String::as_str);
        rebased.add(token.get_dst_line(), token.get_dst_col(), token.get_src_line(), token.get_src_col(), source, token.get_name(), token.is_range());
    }
    Some(rebased.into_sourcemap())
}

pub(super) struct Positions {
    input: Lines,
    output: Lines,
    spans: Vec<Span>,
}

impl Positions {
    pub fn source_position(&self, line: u32, column: u32) -> Option<(u32, u32)> {
        let byte = self.output.offset_at(line, column)?;
        let index = self.spans.partition_point(|span| span.generated + span.source.len() <= byte);
        let span = self.spans.get(index)?;
        let offset = byte.checked_sub(span.generated)?;
        self.input.position(span.source.start + offset)
    }
}

struct Lines {
    lines: Vec<Line>,
}

struct Line {
    start: usize,
    end: usize,
    non_ascii: Vec<(usize, u32)>,
}

impl Lines {
    fn new(text: &str) -> Self {
        let mut line = Line { start: 0, end: 0, non_ascii: Vec::new() };
        let mut column = 0;
        let mut lines = Vec::new();
        let mut chars = text.char_indices().peekable();
        while let Some((byte, value)) = chars.next() {
            if matches!(value, '\r' | '\n' | '\u{2028}' | '\u{2029}') {
                line.end = byte;
                let mut start = byte + value.len_utf8();
                if value == '\r' && chars.peek().is_some_and(|(_, next)| *next == '\n') {
                    chars.next();
                    start += 1;
                }
                lines.push(line);
                line = Line { start, end: 0, non_ascii: Vec::new() };
                column = 0;
                continue;
            }
            column += value.len_utf16() as u32;
            if !value.is_ascii() {
                line.non_ascii.push((byte + value.len_utf8(), column));
            }
        }
        line.end = text.len();
        lines.push(line);
        Self { lines }
    }

    fn offset(&self, text: &str, line: u32, column: u32) -> Option<usize> {
        self.offset_at(line, column).filter(|&byte| text.is_char_boundary(byte))
    }

    fn offset_at(&self, line: u32, column: u32) -> Option<usize> {
        let line = self.lines.get(line as usize)?;
        let index = line.non_ascii.partition_point(|&(_, at)| at <= column);
        let (start, start_column) = index.checked_sub(1).map_or((line.start, 0), |index| line.non_ascii[index]);
        let byte = start.checked_add((column - start_column) as usize)?;
        (byte <= line.end).then_some(byte)
    }

    fn position(&self, byte: usize) -> Option<(u32, u32)> {
        let index = self.lines.partition_point(|line| line.start <= byte).checked_sub(1)?;
        let line = &self.lines[index];
        let wide = line.non_ascii.partition_point(|&(end, _)| end <= byte);
        let (start, column) = wide.checked_sub(1).map_or((line.start, 0), |index| line.non_ascii[index]);
        (byte <= line.end).then_some((index as u32, column + (byte - start) as u32))
    }
}
