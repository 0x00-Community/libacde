use std::collections::VecDeque;
use std::sync::Arc;

use acdom::BaseDocument;
use acdom::node::ElementData;
use acdom::traits::net::{Bytes, NetHandler};

pub(crate) struct Arrival {
    handler: Box<dyn NetHandler>,
    resolved: String,
    bytes: Option<Bytes>,
    opaque: bool,
}

impl Arrival {
    pub(crate) fn new(handler: Box<dyn NetHandler>, resolved: String, bytes: Option<Bytes>, opaque: bool) -> Self {
        Self { handler, resolved, bytes, opaque }
    }

    fn deliver(self) {
        let mut handler = self.handler;
        if self.opaque {
            handler.opaque();
        }
        match self.bytes {
            Some(bytes) => handler.bytes(self.resolved, bytes),
            None => handler.failed(self.resolved),
        }
    }
}

pub(crate) type Images = Arc<parking_lot::Mutex<VecDeque<Arrival>>>;

pub(crate) fn html_name(element: &ElementData) -> Option<&str> {
    (element.name.ns == acdom::ns!(html)).then_some(&*element.name.local)
}

pub(crate) fn foreign_image(element: &ElementData) -> bool {
    element.image_data().is_some_and(|image| !image.origin_clean())
}

pub(crate) fn settle(images: &Images, doc: &mut BaseDocument) {
    let arrivals: Vec<Arrival> = std::mem::take(&mut *images.lock()).into();
    if !arrivals.is_empty() {
        deliver(arrivals);
    }
    doc.handle_messages();
}

fn deliver(run: Vec<Arrival>) {
    let lanes = std::thread::available_parallelism().map_or(1, std::num::NonZero::get).min(run.len());
    if lanes <= 1 {
        run.into_iter().for_each(Arrival::deliver);
        return;
    }
    let mut lanes: Vec<Vec<Arrival>> = (0..lanes).map(|_| Vec::new()).collect();
    let count = lanes.len();
    for (i, arrival) in run.into_iter().enumerate() {
        lanes[i % count].push(arrival);
    }
    std::thread::scope(|scope| {
        for lane in lanes {
            scope.spawn(move || lane.into_iter().for_each(Arrival::deliver));
        }
    });
}
