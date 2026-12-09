use std::cell::RefCell;
use std::collections::HashMap;

use crate::host::realm::realm_local;
use crate::runtime::FetchDestination as Destination;

const MAX_HELD: usize = 4096;

#[derive(Debug)]
pub(crate) struct Sealed {
    pub body: Vec<u8>,
    pub destination: Destination,
    pub encoding: &'static encoding_rs::Encoding,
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
    let sealed = HELD.with(|held| held.borrow_mut().bodies.remove(&handle))?;
    (sealed.destination == destination).then_some(sealed)
}

pub(crate) fn clear() {
    let held = HELD.with(|held| std::mem::take(&mut *held.borrow_mut()));
    drop(held);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sealed(destination: Destination, size: usize) -> Sealed {
        Sealed { body: vec![7; size], destination, encoding: encoding_rs::UTF_8, _held: crate::runtime::FetchShare::default().hold() }
    }

    #[test]
    fn a_handle_is_used_once_and_only_for_what_it_was_fetched_as() {
        clear();
        let image = hold(sealed(Destination::Image, 3)).expect("held");
        assert!(take(image, Destination::Style).is_none(), "an image is no style sheet");
        assert!(take(image, Destination::Image).is_none(), "a wrong use spends the handle");
        let script = hold(sealed(Destination::Script, 2)).expect("held");
        assert_eq!(take(script, Destination::Script).map(|s| s.body), Some(vec![7, 7]));
        assert!(take(script, Destination::Script).is_none(), "used once");
        assert!(take(0, Destination::Image).is_none());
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
