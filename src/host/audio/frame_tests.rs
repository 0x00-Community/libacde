use super::AUDIO;
use super::video::fits;

#[test]
fn a_frame_is_shown_only_when_its_size_fits_the_device_and_its_bytes() {
    assert!(fits((2, 2), 16, 16384));
    assert!(!fits((65536, 65536), 0, u32::MAX), "a size whose byte count wraps in u32 is not taken for zero bytes");
    assert!(!fits((1, 20000), 80000, 16384), "a side past the device's texture limit");
    assert!(!fits((2, 2), 15, 16384), "fewer bytes than the size needs");
    assert!(!fits((0, 4), 0, 16384));
}

#[test]
fn a_pushed_frame_past_what_a_canvas_may_be_is_refused() {
    let (side, _) = crate::render::canvas_limits();
    crate::host::j8web::test_page(
        &[("audio", AUDIO)],
        || {},
        |eval| {
            let push = |width: u32, height: u32| {
                let pixels = format!("new Uint8Array({width} * {height} * 4)");
                eval(&format!("(() => {{ try {{ audio.pushFrame(1, {pixels}, {width}, {height}); return 'taken' }} catch (e) {{ return e.name }} }})()"))
            };
            assert_eq!(push(2, 2), "taken");
            assert_eq!(push(1, side + 1), "RangeError", "a frame no canvas or texture of this device can hold");
            assert_eq!(push(side + 1, 1), "RangeError");
        },
    );
}
