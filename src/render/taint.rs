use std::any::Any;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Weak};

use acdom::BaseDocument;
use acdom::node::{ElementData, ImageData, ImageResourceData};
use acdom::traits::net::{Bytes, NetHandler};

use crate::render::net::Starter;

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

#[derive(Default)]
pub(crate) struct Inbox {
    asked: Vec<(String, Box<dyn NetHandler>)>,
    arrivals: VecDeque<Arrival>,
    opaque: HashSet<String>,
    reused_opaque: bool,
}

impl Inbox {
    pub(crate) fn ask(&mut self, url: String, handler: Box<dyn NetHandler>) {
        self.asked.push((url, handler));
    }

    pub(crate) fn arrive(&mut self, arrival: Arrival) {
        self.arrivals.push_back(arrival);
    }

    pub(crate) fn reused(&mut self, url: &str) {
        self.reused_opaque |= self.opaque.contains(url);
    }
}

pub(crate) type Images = Arc<parking_lot::Mutex<Inbox>>;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Identity {
    Raster(u64),
    Svg(usize),
}

enum Kept {
    Raster(peniko::WeakBlob<u8>),
    Svg(Weak<dyn Any + Send + Sync>),
}

impl Kept {
    fn live(&self) -> bool {
        match self {
            Kept::Raster(blob) => blob.upgrade().is_some(),
            Kept::Svg(tree) => tree.strong_count() > 0,
        }
    }
}

struct Seen {
    foreign: bool,
    kept: Kept,
}

fn identity(image: &ImageData) -> Option<(Identity, Kept)> {
    match image {
        ImageData::Raster(raster) => Some((Identity::Raster(raster.data.id()), Kept::Raster(raster.data.downgrade()))),
        ImageData::Svg(svg) => {
            let tree: Weak<dyn Any + Send + Sync> = Arc::downgrade(&svg.tree) as _;
            Some((Identity::Svg(Arc::as_ptr(&svg.tree) as *const () as usize), Kept::Svg(tree)))
        }
        ImageData::None => None,
    }
}

fn fetched(element: &ElementData) -> Option<&ImageData> {
    (&*element.name.local == "img").then(|| element.image_data()).flatten()
}

fn layers(element: &ElementData) -> impl Iterator<Item = &ImageResourceData> {
    element.background_images.iter().chain(element.mask_images.iter()).flatten()
}

pub(crate) struct Taint {
    images: Images,
    starter: Option<Starter>,
    seen: HashMap<Identity, Seen>,
}

impl Taint {
    pub(crate) fn new(images: Images, starter: Option<Starter>) -> Self {
        Self { images, starter, seen: HashMap::new() }
    }

    pub(crate) fn settle(&mut self, doc: &mut BaseDocument) {
        let asked = std::mem::take(&mut self.images.lock().asked);
        if let Some(starter) = &self.starter {
            for (url, handler) in asked {
                let cors = asked_with(doc, &url);
                starter.start(url, "image", cors, handler);
            }
        }
        doc.handle_messages();
        let (arrivals, looked) = {
            let mut inbox = self.images.lock();
            (std::mem::take(&mut inbox.arrivals), inbox.reused_opaque)
        };
        if arrivals.is_empty() && !looked {
            return;
        }
        self.sweep(doc, None);
        self.images.lock().reused_opaque = false;
        let mut arrivals = arrivals.into_iter().peekable();
        while let Some(first) = arrivals.next() {
            let opaque = first.opaque;
            let mut run = vec![first];
            while let Some(next) = arrivals.next_if(|a| a.opaque == opaque) {
                run.push(next);
            }
            if opaque {
                let mut inbox = self.images.lock();
                inbox.opaque.extend(run.iter().filter(|a| a.bytes.is_some()).map(|a| a.resolved.clone()));
            }
            deliver(run);
            doc.handle_messages();
            self.sweep(doc, Some(opaque));
        }
        self.seen.retain(|_, seen| seen.kept.live());
    }

    fn sweep(&mut self, doc: &BaseDocument, delivered: Option<bool>) {
        let inbox = self.images.lock();
        let mut found = Vec::new();
        for (_, node) in doc.tree().iter() {
            let Some(element) = node.element_data() else { continue };
            if let Some(image) = fetched(element) {
                found.push((image, delivered.unwrap_or(inbox.reused_opaque)));
            }
            for layer in layers(element) {
                found.push((&layer.image, delivered.unwrap_or_else(|| inbox.opaque.contains(layer.url.as_str()))));
            }
        }
        for (image, foreign) in found {
            if let Some((id, kept)) = identity(image) {
                self.seen.entry(id).or_insert(Seen { foreign, kept });
            }
        }
    }

    fn class(&self, image: &ImageData, unknown: impl FnOnce(&Inbox) -> bool) -> bool {
        let Some((id, _)) = identity(image) else { return false };
        match self.seen.get(&id) {
            Some(seen) => seen.foreign,
            None => unknown(&self.images.lock()),
        }
    }

    pub(crate) fn foreign_image(&self, element: &ElementData) -> bool {
        fetched(element).is_some_and(|image| self.class(image, |inbox| inbox.reused_opaque))
    }
}

fn asked_with(doc: &BaseDocument, url: &str) -> &'static str {
    let mut modes = doc.tree().iter().filter_map(|(_, node)| {
        node.element_data().filter(|e| &*e.name.local == "img" && e.name.ns == acdom::ns!(html))?;
        let src = node.attr(acdom::local_name!("src")).filter(|src| !src.is_empty())?;
        (doc.base_url().join(src).ok()?.as_str() == url).then(|| match node.attr(acdom::local_name!("crossorigin")) {
            None => "",
            Some(mode) if mode.eq_ignore_ascii_case("use-credentials") => "use-credentials",
            Some(_) => "anonymous",
        })
    });
    let first = modes.next().unwrap_or_default();
    if modes.all(|mode| mode == first) { first } else { "" }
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
