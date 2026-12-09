use std::pin::Pin;

use futures_util::Stream;
use ntex::util::Bytes;

pub const PIECES_IN_FLIGHT: usize = 2;

pub struct Piece {
    pub bytes: Bytes,
    pub taken: Box<dyn FnOnce() + Send>,
}

pub enum Sent {
    Piece(Piece),
    End,
    Failed(String),
}

pub type Pieces = async_channel::Receiver<Sent>;

pub fn pieces() -> (async_channel::Sender<Sent>, Pieces) {
    async_channel::bounded(PIECES_IN_FLIGHT + 1)
}

pub enum Upload {
    Bytes(Bytes),
    Stream { size: Option<u64>, pieces: Pieces },
}

impl Upload {
    pub fn size(&self) -> Option<u64> {
        match self {
            Self::Bytes(bytes) => Some(bytes.len() as u64),
            Self::Stream { size, .. } => *size,
        }
    }

    pub(crate) fn chunks(self, most: usize) -> Chunks {
        match self {
            Self::Bytes(bytes) => {
                let parts = (0..bytes.len()).step_by(most.max(1)).map(move |at| Ok(bytes.slice(at..(at + most).min(bytes.len())))).collect::<Vec<_>>();
                Box::pin(futures_util::stream::iter(parts))
            }
            Self::Stream { size, pieces } => streamed(size, pieces),
        }
    }
}

pub(crate) type Chunks = Pin<Box<dyn Stream<Item = Result<Bytes, String>> + Send>>;

fn streamed(size: Option<u64>, pieces: Pieces) -> Chunks {
    Box::pin(futures_util::stream::unfold(Some((pieces, 0u64)), move |state| async move {
        let (pieces, sent) = state?;
        let failed = |why: String| Some((Err(why), None));
        match pieces.recv().await {
            Ok(Sent::Piece(Piece { bytes, taken })) => {
                let sent = sent + bytes.len() as u64;
                if let Some(size) = size.filter(|size| sent > *size) {
                    return failed(format!("the request body is longer than its {size} bytes"));
                }
                taken();
                Some((Ok(bytes), Some((pieces, sent))))
            }
            Ok(Sent::End) => match size.filter(|size| *size != sent) {
                Some(size) => failed(format!("the request body ended after {sent} of its {size} bytes")),
                None => None,
            },
            Ok(Sent::Failed(why)) => failed(why),
            Err(_) => failed("the page stopped sending the request body".into()),
        }
    }))
}
