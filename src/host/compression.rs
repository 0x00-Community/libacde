use std::cell::RefCell;
use std::io::{self, Write};

use flate2::Compression;
use flate2::write::{DeflateDecoder, DeflateEncoder, GzDecoder, GzEncoder, ZlibDecoder, ZlibEncoder};

use crate::host::binding::{ArgBytes, ByteSource, Error, ErrorKind, Slab, Value};

trait Coder {
    fn write_some(&mut self, bytes: &[u8]) -> io::Result<usize>;
    fn out(&mut self) -> &mut Vec<u8>;
    fn finish(self: Box<Self>) -> io::Result<Vec<u8>>;
}

const PIECE: usize = 64 << 10;
const STEP: usize = 4 << 20;

macro_rules! coder {
    ($($kind:ident),*) => {$(
        impl Coder for $kind<Vec<u8>> {
            fn write_some(&mut self, bytes: &[u8]) -> io::Result<usize> {
                self.write(bytes)
            }

            fn out(&mut self) -> &mut Vec<u8> {
                self.get_mut()
            }

            fn finish(self: Box<Self>) -> io::Result<Vec<u8>> {
                (*self).finish()
            }
        }
    )*};
}

coder!(DeflateDecoder, DeflateEncoder, GzDecoder, GzEncoder, ZlibDecoder, ZlibEncoder);

fn coder(format: &str, compress: bool) -> Option<Box<dyn Coder>> {
    let (out, level) = (Vec::new(), Compression::default());
    Some(match (format, compress) {
        ("deflate", true) => Box::new(ZlibEncoder::new(out, level)),
        ("deflate", false) => Box::new(ZlibDecoder::new(out)),
        ("deflate-raw", true) => Box::new(DeflateEncoder::new(out, level)),
        ("deflate-raw", false) => Box::new(DeflateDecoder::new(out)),
        ("gzip", true) => Box::new(GzEncoder::new(out, level)),
        ("gzip", false) => Box::new(GzDecoder::new(out)),
        _ => return None,
    })
}

crate::host::realm::realm_local! {
    static CODERS: RefCell<Slab<Box<dyn Coder>>> = RefCell::default();
}

fn failed(e: &io::Error) -> Error {
    Error::new(ErrorKind::Type, format!("The compressed data is invalid: {e}"))
}

fn open(format: &str, compress: bool) -> Result<u32, Error> {
    let coder = coder(format, compress).ok_or_else(|| Error::new(ErrorKind::Type, format!("Unsupported compression format: '{format}'")))?;
    Ok(CODERS.with(|c| c.borrow_mut().add(coder)))
}

fn closed() -> Error {
    Error::new(ErrorKind::Type, "The stream is closed")
}

fn pump(coder: &mut dyn Coder, bytes: &[u8], done: &mut usize, allowed: usize) -> io::Result<()> {
    let room = allowed.saturating_sub(coder.out().len());
    if coder.out().try_reserve_exact(room).is_err() {
        return Err(io::ErrorKind::OutOfMemory.into());
    }
    while *done < bytes.len() && coder.out().len().saturating_add(PIECE) <= allowed {
        let end = bytes.len().min(done.saturating_add(PIECE));
        match coder.write_some(&bytes[*done..end])? {
            0 => return Err(io::ErrorKind::WriteZero.into()),
            read => *done += read,
        }
    }
    Ok(())
}

fn push(id: u32, source: &mut dyn ByteSource) -> Result<Vec<u8>, Error> {
    let Some(len) = source.size() else {
        close(id);
        return Err(Error::new(ErrorKind::Type, "The chunk is not a BufferSource"));
    };
    let mut done = 0;
    let mut allowed = 0;
    let mut more = len.saturating_add(PIECE);
    loop {
        if !source.reserve(more) {
            close(id);
            return Err(Error::new(ErrorKind::Range, "The output of this chunk does not fit in memory"));
        }
        allowed += more;
        let mut pumped = Err(closed());
        source.with(&mut |bytes| {
            pumped = CODERS.with(|c| c.borrow_mut().get_mut(&id).map(|coder| pump(&mut **coder, bytes, &mut done, allowed)).ok_or_else(closed));
        });
        match pumped {
            Ok(Ok(())) if done >= len => break,
            Ok(Ok(())) => more = STEP.max(allowed / 2),
            Ok(Err(e)) => {
                close(id);
                return Err(failed(&e));
            }
            Err(e) => return Err(e),
        }
    }
    CODERS.with(|c| c.borrow_mut().get_mut(&id).map(|coder| std::mem::take(coder.out()))).ok_or_else(closed)
}

fn finish(id: u32) -> Result<Vec<u8>, Error> {
    let coder = CODERS.with(|c| c.borrow_mut().remove(&id)).ok_or_else(closed)?;
    coder.finish().map_err(|e| failed(&e))
}

fn close(id: u32) {
    let coder = CODERS.with(|c| c.borrow_mut().remove(&id));
    drop(coder);
}

crate::host::binding::natives! { pub(crate) COMPRESSION:
    "open" => fn open_native(args) { open(&args.string(0), args.bool(1)).map(Value::from) }
    "push" => fn push_native(args) {
        let id = args.u32(0);
        push(id, &mut ArgBytes { args, at: 1 }).map(Value::from)
    }
    "finish" => fn finish_native(args) { finish(args.u32(0)).map(Value::from) }
    "close" => fn close_native(args) {
        close(args.u32(0));
        Ok(Value::Undefined)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::binding::GivenBytes;

    fn run(format: &str, compress: bool, chunks: &[&[u8]]) -> Result<Vec<u8>, Error> {
        let id = open(format, compress)?;
        let mut out = Vec::new();
        for chunk in chunks {
            out.extend(push(id, &mut GivenBytes(chunk))?);
        }
        out.extend(finish(id)?);
        Ok(out)
    }

    const TEXT: &[u8] = b"a document, a document, a document with some repetition in it";

    #[test]
    fn every_format_round_trips_in_pieces() {
        for format in ["deflate", "deflate-raw", "gzip"] {
            let packed = run(format, true, &[&TEXT[..10], &TEXT[10..]]).expect("compresses");
            let (head, tail) = packed.split_at(packed.len() / 2);
            assert_eq!(run(format, false, &[head, tail]).expect("decompresses"), TEXT, "{format}");
        }
    }

    #[test]
    fn truncated_trailing_and_corrupt_input_fail() {
        for format in ["deflate", "deflate-raw", "gzip"] {
            let packed = run(format, true, &[TEXT]).expect("compresses");
            assert!(run(format, false, &[&packed[..packed.len() - 3]]).is_err(), "{format}: truncated");
            assert!(run(format, false, &[&packed, b"extra"]).is_err(), "{format}: trailing data");
        }
        assert!(run("gzip", false, &[b"not gzip at all"]).is_err(), "corrupt");
        assert!(open("brotli", true).is_err(), "unknown format");
    }
}
