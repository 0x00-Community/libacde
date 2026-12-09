use crate::host::binding::Value;

crate::host::binding::natives! { PROBE:
    "clear" => fn clear(args) {
        super::clear();
        Ok(Value::Undefined)
    }
    "contents" => fn contents(args) {
        let id = args.u32(0);
        let Some(buffer) = super::with_state(|s| match s.objects.get(&id) {
            Some(super::Obj::Buffer(b)) => Some(b.buffer.clone()),
            _ => None,
        }) else {
            return Ok(Value::Null);
        };
        let gpu = super::with_state(|s| s.gpu()).map_err(crate::host::binding::Error::from)?;
        let (tx, rx) = std::sync::mpsc::channel();
        buffer.slice(..).map_async(wgpu::MapMode::Read, move |result| _ = tx.send(result.is_ok()));
        let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
        if rx.recv().ok() != Some(true) {
            return Ok(Value::Null);
        }
        let bytes = buffer.slice(..).get_mapped_range().map(|view| view.to_vec()).unwrap_or_default();
        buffer.unmap();
        Ok(Value::from(bytes.iter().map(u8::to_string).collect::<Vec<_>>().join(",")))
    }
}

fn page<R>(run: impl FnOnce(&dyn Fn(&str) -> String) -> R) -> Option<R> {
    let Some(gpu) = crate::gpu::Gpu::shared() else {
        eprintln!("no GPU adapter here: mapped-at-creation buffers are unverified");
        return None;
    };
    let setup = move || super::with_state(|s| s.gpu = Some(Some(gpu)));
    Some(crate::host::j8web::test_page(&[("gpu", super::GPU), ("probe", PROBE)], setup, |eval| {
        eval("var dev = gpu.createDevice([], {}, () => {}, () => {})");
        eval("var make = (size, usage) => gpu.createBuffer(dev, JSON.stringify({ size, usage, mappedAtCreation: true }))");
        eval(
            "var range = (b, offset, size) => { try { return String(gpu.getMappedRange(b, offset, size).byteLength) } catch (e) { return e.name + ': ' + e.message } }",
        );
        eval("var made = (size, usage) => { try { return String(make(size, usage)) } catch (e) { return e.name } }");
        let result = run(eval);
        eval("probe.clear()");
        result
    }))
}

#[test]
fn a_range_of_a_buffer_mapped_at_creation_is_handed_out_once() {
    page(|eval| {
        eval("var b = make(16, 6)");
        eval("var first = gpu.getMappedRange(b, 0, 8)");
        assert!(eval("range(b, 0, 8)").starts_with("Error: OperationError"), "the same range twice");
        assert!(eval("range(b, 4, 8)").starts_with("Error: OperationError"), "an overlapping range");
        eval("var second = gpu.getMappedRange(b, 8, 8)");
        assert_eq!(eval("String(second.byteLength)"), "8");
        eval("gpu.unmap(dev, b, [0, 8], first, second)");
        assert!(eval("range(b, 0, 8)").starts_with("Error: OperationError"), "after unmap");
    });
}

#[test]
fn what_a_page_writes_into_a_range_mapped_at_creation_lands_in_the_buffer() {
    page(|eval| {
        eval("var b = make(16, 9)");
        eval("var r = gpu.getMappedRange(b, 0, 16); new Uint8Array(r).set([1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16])");
        eval("gpu.unmap(dev, b, [0], r)");
        assert_eq!(eval("String(r.byteLength)"), "0", "the range is detached");
        assert_eq!(eval("probe.contents(b)"), "1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16");
    });
}

#[test]
fn an_invalid_buffer_mapped_at_creation_still_lends_a_range() {
    page(|eval| {
        eval("var bad = make(16, 3)");
        assert_eq!(eval("range(bad, 0, 16)"), "16");
        assert!(eval("range(bad, 0, 16)").starts_with("Error: OperationError"));
        eval("gpu.unmap(dev, bad, [])");
    });
}

#[test]
fn buffers_mapped_at_creation_share_one_budget_per_realm() {
    let most = super::MAPPED_AT_CREATION_BUDGET;
    page(|eval| {
        eval(&format!("var big = make({}, 4)", most / 2));
        eval(&format!("var other = make({}, 4)", most / 2));
        assert_eq!(eval("made(16, 4)"), "RangeError", "the realm's budget is used up");
        eval("gpu.unmap(dev, big, [])");
        assert_ne!(eval("made(16, 4)"), "RangeError", "an unmapped buffer gives its share back");
        eval("gpu.destroyBuffer(dev, other)");
        assert_ne!(eval(&format!("made({}, 4)", most / 2)), "RangeError", "a destroyed buffer gives its share back");
        eval("gpu.drop(made(16, 4))");
        assert_ne!(eval(&format!("made({}, 4)", most / 2 - 16)), "RangeError", "a dropped buffer gives its share back");
        assert_eq!(eval("made(32, 4)"), "RangeError");
    });
}

#[test]
fn a_buffer_stays_mapped_while_a_range_it_handed_out_is_attached() {
    page(|eval| {
        eval("var unmap = (b, ...given) => { try { gpu.unmap(dev, b, given.map(() => 0), ...given); return 'unmapped' } catch (e) { return e.message } }");
        for usage in [6, 9] {
            eval(&format!("var b = make(16, {usage}); var r = gpu.getMappedRange(b, 0, 16)"));
            let unmapped = eval("unmap(b)");
            assert!(unmapped.contains("OperationError"), "usage {usage}: unmapping without the range: {unmapped}");
            assert_eq!(eval("new Uint8Array(r).fill(7); String(r.byteLength)"), "16", "usage {usage}: the range is still the page's");
            assert_eq!(eval("unmap(b, r)"), "unmapped", "usage {usage}");
            assert_eq!(eval("String(r.byteLength)"), "0", "usage {usage}: the range is detached");
        }
        assert_eq!(eval("probe.contents(b)"), "7,7,7,7,7,7,7,7,7,7,7,7,7,7,7,7");
    });
}

#[test]
fn a_dropped_buffer_keeps_its_share_while_a_range_it_handed_out_lives() {
    let most = super::MAPPED_AT_CREATION_BUDGET;
    page(|eval| {
        eval(&format!("var big = make({}, 9); var kept = gpu.getMappedRange(big, 0, 64)", most / 2));
        eval("gpu.drop(big)");
        assert_eq!(eval(&format!("made({}, 4)", most / 2 + 16)), "RangeError", "the range still holds the share");
        eval("gpu.unmap(dev, 0, [0], kept)");
        assert_ne!(eval(&format!("made({}, 4)", most / 2 + 16)), "RangeError", "the share is back once the range is gone");
    });
}

#[test]
fn a_buffer_mapped_at_creation_lends_nothing_once_its_device_is_destroyed() {
    page(|eval| {
        eval("var other = gpu.createDevice([], {}, () => {}, () => {})");
        eval("var b = gpu.createBuffer(other, JSON.stringify({ size: 16, usage: 3, mappedAtCreation: true }))");
        eval("gpu.destroyDevice(other)");
        assert!(eval("range(b, 0, 16)").starts_with("Error: OperationError"));
    });
}
