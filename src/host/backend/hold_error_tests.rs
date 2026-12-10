use super::*;
use crate::runtime::{FetchDestination, FetchShare};

fn sealed(share: &FetchShare) -> Event {
    Event::Sealed { body: b"PNG".to_vec(), destination: FetchDestination::Image, encoding: encoding_rs::UTF_8, consumer: None, held: share.hold() }
}

#[test]
fn a_body_the_runtime_cannot_hold_fails_as_a_network_error() {
    let share = FetchShare::default();
    let mut handed = 0;
    let refused = loop {
        let Value::Object(fields) = event_value(sealed(&share)) else { panic!("an object") };
        match &fields[..] {
            [(_, Value::String(kind)), _] if kind == "sealed" => handed += 1,
            _ => break fields,
        }
        assert!(handed <= 1 << 16, "the runtime holds sealed bodies without end");
    };
    sealed::clear();
    let [(_, Value::String(kind)), (_, Value::String(message))] = &refused[..] else { panic!("an error with a message") };
    assert_eq!((kind.as_str(), message.as_str()), ("error", crate::runtime::NETWORK_ERROR), "after {handed} held bodies");
}
