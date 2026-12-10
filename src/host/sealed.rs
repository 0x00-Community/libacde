use std::cell::RefCell;
use std::collections::HashMap;

use crate::host::realm::realm_local;
use crate::runtime::FetchDestination as Destination;

const MAX_HELD: usize = 4096;

#[derive(Debug)]
pub(crate) enum Body {
    Whole(Vec<u8>),
    Media(crate::runtime::MediaResource),
}

impl Body {
    pub(crate) fn whole(self) -> Option<Vec<u8>> {
        match self {
            Body::Whole(bytes) => Some(bytes),
            Body::Media(_) => None,
        }
    }
}

#[derive(Debug)]
pub(crate) struct Sealed {
    pub body: Body,
    pub destination: Destination,
    pub encoding: &'static encoding_rs::Encoding,
    pub consumer: Option<u32>,
    pub _held: crate::runtime::FetchHeld,
}

#[derive(Default)]
struct Held {
    next: u32,
    bodies: HashMap<u32, Sealed>,
}

realm_local! {
    static HELD: RefCell<Held> = RefCell::default();
}

pub(crate) fn hold(sealed: Sealed) -> Result<u32, String> {
    HELD.with(|held| {
        let mut held = held.borrow_mut();
        if held.bodies.len() >= MAX_HELD {
            return Err(format!("more than {MAX_HELD} opaque responses wait to be used"));
        }
        held.next = held.next.wrapping_add(1).max(1);
        while held.bodies.contains_key(&held.next) {
            held.next = held.next.wrapping_add(1).max(1);
        }
        let handle = held.next;
        held.bodies.insert(handle, sealed);
        Ok(handle)
    })
}

pub(crate) fn take(handle: u32, destination: Destination) -> Option<Sealed> {
    taken(handle, destination, None)
}

pub(crate) fn take_for(handle: u32, destination: Destination, consumer: u32) -> Option<Sealed> {
    taken(handle, destination, Some(consumer))
}

fn taken(handle: u32, destination: Destination, consumer: Option<u32>) -> Option<Sealed> {
    let sealed = HELD.with(|held| held.borrow_mut().bodies.remove(&handle))?;
    let fits = match sealed.consumer {
        Some(bound) => consumer == Some(bound),
        None => destination != Destination::Media,
    };
    (sealed.destination == destination && fits).then_some(sealed)
}

pub(crate) fn clear() {
    let held = HELD.with(|held| std::mem::take(&mut *held.borrow_mut()));
    drop(held);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sealed(destination: Destination, size: usize) -> Sealed {
        Sealed {
            body: Body::Whole(vec![7; size]),
            destination,
            encoding: encoding_rs::UTF_8,
            consumer: None,
            _held: crate::runtime::FetchShare::default().hold(),
        }
    }

    #[test]
    fn a_handle_is_used_once_and_only_for_what_it_was_fetched_as() {
        clear();
        let image = hold(sealed(Destination::Image, 3)).expect("held");
        assert!(take(image, Destination::Style).is_none(), "an image is no style sheet");
        assert!(take(image, Destination::Image).is_none(), "a wrong use spends the handle");
        let script = hold(sealed(Destination::Script, 2)).expect("held");
        assert_eq!(take(script, Destination::Script).and_then(|s| s.body.whole()), Some(vec![7, 7]));
        assert!(take(script, Destination::Script).is_none(), "used once");
        assert!(take(0, Destination::Image).is_none());
        let media = |consumer| hold(Sealed { consumer, ..sealed(Destination::Media, 1) }).expect("held");
        assert!(take(media(Some(7)), Destination::Media).is_none(), "a media body only for its element");
        assert!(take_for(media(Some(7)), Destination::Media, 8).is_none(), "not another element");
        assert!(take_for(media(None), Destination::Media, 7).is_none(), "nor one fetched for no element");
        assert!(take_for(media(Some(7)), Destination::Media, 7).is_some());
        clear();
    }

    #[test]
    fn unused_bodies_are_bounded_and_cleared_with_the_realm() {
        clear();
        let handles: Vec<u32> = (0..MAX_HELD).map(|_| hold(sealed(Destination::Image, 1)).expect("held")).collect();
        assert!(hold(sealed(Destination::Image, 1)).is_err(), "past the count bound");
        assert!(take(handles[0], Destination::Image).is_some());
        let again = hold(sealed(Destination::Image, 1)).expect("room again once used");
        clear();
        assert!(take(again, Destination::Image).is_none());
    }
}
