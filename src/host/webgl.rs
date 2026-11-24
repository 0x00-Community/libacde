use std::cell::RefCell;
use std::panic::AssertUnwindSafe;
use std::sync::Arc;

use crate::host::bind;
use crate::host::binding::{Args, Buffer, Callback, Element, Error, Input, Post, Value};
use crate::webgl::state::Generic;
use crate::webgl::{ActiveInfo, Attributes, ClearColor, Context, Param, Setter, TexSource};

struct Entry {
    gl: Context,
    node: u32,
}

#[derive(Default)]
struct State {
    contexts: bind::Slab<Entry>,
    lost: Option<Callback>,
    listener: Option<(Arc<crate::gpu::Gpu>, u64)>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

pub fn clear() {
    crate::host::gpuwatch::clear();
    let state = STATE.with(|s| std::mem::take(&mut *s.borrow_mut()));
    if let Some((gpu, id)) = &state.listener {
        gpu.forget_lost(*id);
    }
    drop(state);
}

pub fn install(scope: &mut v8::PinScope, natives: v8::Local<v8::Object>) {
    let webgl = v8::Object::new(scope);
    crate::host::binding::v8::install(scope, webgl, WEBGL);
    bind::set(scope, natives, "webgl", webgl.into());
}

fn uint(a: &mut dyn Args, n: usize) -> u32 {
    let x = a.f64(n);
    if x.is_finite() { x as i64 as u32 } else { 0 }
}

fn int(a: &mut dyn Args, n: usize) -> i32 {
    let x = a.f64(n);
    if x.is_finite() { x.clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32 } else { 0 }
}

fn long(a: &mut dyn Args, n: usize) -> i64 {
    let x = a.f64(n);
    if x.is_finite() { x as i64 } else { 0 }
}

fn handle(a: &mut dyn Args, n: usize) -> Option<u32> {
    let v = uint(a, n);
    (v != 0).then_some(v)
}

fn truthy(input: &Input) -> Option<bool> {
    Some(match input {
        Input::Undefined => return None,
        Input::Null => false,
        Input::Bool(b) => *b,
        Input::Number(n) => *n != 0.0 && !n.is_nan(),
        Input::String(s) => !s.is_empty(),
        Input::Bytes(_) | Input::Array(_) | Input::Object(_) | Input::Other => true,
    })
}

fn panic_message(panic: &(dyn std::any::Any + Send)) -> String {
    panic.downcast_ref::<String>().cloned().or_else(|| panic.downcast_ref::<&str>().map(|s| (*s).to_owned())).unwrap_or_default()
}

fn on<R: Reply>(a: &mut dyn Args, name: &str, f: impl FnOnce(&mut dyn Args, &mut Context) -> R) -> Result<Value, Error> {
    let context = uint(a, 0);
    let ran = std::panic::catch_unwind(AssertUnwindSafe(|| {
        STATE.with(|s| match s.borrow_mut().contexts.get_mut(&context) {
            Some(entry) if !entry.gl.lost => f(a, &mut entry.gl).reply(),
            _ => Value::Null,
        })
    }));
    Ok(ran.unwrap_or_else(|panic| {
        log::error!("webgl {name}: {}", panic_message(&*panic));
        Value::Undefined
    }))
}

trait Reply {
    fn reply(self) -> Value;
}

macro_rules! reply_into {
    ($($t:ty),*) => {$(
        impl Reply for $t {
            fn reply(self) -> Value {
                self.into()
            }
        }
    )*};
}

reply_into!((), u32, i32, f64, bool, Option<u32>, Option<String>, Option<f32>, Value);

impl Reply for Param {
    fn reply(self) -> Value {
        param(self)
    }
}

impl Reply for Option<ActiveInfo> {
    fn reply(self) -> Value {
        self.map_or(Value::Null, |info| Value::Object(vec![("name", info.name.into()), ("size", info.size.into()), ("type", info.ty.into())]))
    }
}

impl Reply for Vec<u32> {
    fn reply(self) -> Value {
        ids(self)
    }
}

fn ids(list: Vec<u32>) -> Value {
    Value::Array(list.into_iter().map(Value::from).collect())
}

fn typed<T: Element>(list: Vec<T>) -> Value {
    Buffer::elements(list).into()
}

fn param(p: Param) -> Value {
    match p {
        Param::Null => Value::Null,
        Param::Bool(b) => b.into(),
        Param::Int(n) => (n as f64).into(),
        Param::Float(f) => f.into(),
        Param::Str(s) => s.into(),
        Param::Ints(v) => typed(v),
        Param::Uints(v) => typed(v),
        Param::Floats(v) => typed(v),
        Param::Bools(v) => Value::Array(v.into_iter().map(Value::from).collect()),
        Param::Object(kind, id) => Value::Object(vec![("kind", kind.into()), ("id", id.into())]),
    }
}

fn uniform_value(ty: u32, value: crate::webgl::Value) -> Value {
    let value = match value {
        crate::webgl::Value::Floats(f) => typed(f),
        crate::webgl::Value::Ints(i) => typed(i),
        crate::webgl::Value::Uints(u) => typed(u),
        crate::webgl::Value::Bools(b) => param(Param::Bools(b)),
    };
    Value::Object(vec![("type", ty.into()), ("value", value)])
}

fn block((name, size, binding, count, indices, vertex, fragment): (String, u32, u32, u32, Vec<u32>, bool, bool)) -> Value {
    Value::Object(vec![
        ("name", name.into()),
        ("size", size.into()),
        ("binding", binding.into()),
        ("count", count.into()),
        ("indices", typed(indices)),
        ("vertex", vertex.into()),
        ("fragment", fragment.into()),
    ])
}

fn member((block, ty, size, offset, array, matrix): (i32, u32, u32, u32, u32, u32)) -> Value {
    Value::Object(vec![
        ("block", block.into()),
        ("type", ty.into()),
        ("size", size.into()),
        ("offset", (if offset == u32::MAX { -1 } else { offset as i32 }).into()),
        ("arrayStride", array.into()),
        ("matrixStride", matrix.into()),
    ])
}

fn attrib(a: crate::webgl::objects::Attrib, g: Generic) -> Value {
    let current = match g {
        Generic::Float(v) => typed(v.to_vec()),
        Generic::Int(v) => typed(v.to_vec()),
        Generic::Uint(v) => typed(v.to_vec()),
    };
    Value::Object(vec![
        ("enabled", a.enabled.into()),
        ("buffer", a.buffer.unwrap_or(0).into()),
        ("size", a.size.into()),
        ("type", a.ty.into()),
        ("normalized", a.normalized.into()),
        ("integer", a.integer.into()),
        ("stride", a.stride.into()),
        ("offset", (a.offset as f64).into()),
        ("divisor", a.divisor.into()),
        ("current", current),
    ])
}

fn setter(kind: u32, n: u32, m: u32) -> Setter {
    match kind {
        0 => Setter::Float(n),
        1 => Setter::Int(n),
        2 => Setter::Uint(n),
        _ => Setter::Matrix(n, m),
    }
}

fn color_of(kind: u32, v: &[u8]) -> ClearColor {
    let word = |i: usize| v.get(i * 4..i * 4 + 4).map_or([0; 4], |b| [b[0], b[1], b[2], b[3]]);
    match kind {
        1 => ClearColor::Int([0, 1, 2, 3].map(|i| i32::from_le_bytes(word(i)))),
        2 => ClearColor::Uint([0, 1, 2, 3].map(|i| u32::from_le_bytes(word(i)))),
        _ => ClearColor::Float([0, 1, 2, 3].map(|i| f32::from_le_bytes(word(i)))),
    }
}

fn source_of(node: u32, contexts: &mut bind::Slab<Entry>, post: &Post) -> Option<TexSource> {
    if let Some(entry) = contexts.values_mut().find(|e| e.node == node) {
        if entry.gl.drawing_dirty() {
            present_entry(entry, post);
        }
        return entry.gl.front().map(TexSource::Gpu);
    }
    match crate::host::dom::with_dom(|dom| dom.image_pixels(node)).and_then(Result::ok).flatten()? {
        crate::render::Pixels::Cpu { width, height, rgba } => Some(TexSource::Cpu { width, height, rgba }),
        crate::render::Pixels::Gpu(image) => Some(TexSource::Gpu(image)),
    }
}

fn present_entry(entry: &mut Entry, post: &Post) -> bool {
    let Some(image) = entry.gl.present() else { return false };
    let (node, data, post) = (entry.node, image.image(), post.clone());
    entry.gl.after_submitted(Box::new(move || {
        post.post(move || {
            if let Some(Err(e)) = crate::host::dom::with_dom(|dom| dom.canvas_image(node, Some(data))) {
                log::warn!("webgl: showing the canvas: {e}");
            }
        });
    }));
    true
}

fn attributes(options: &Input) -> Attributes {
    let flag = |name: &str, default: bool| options.get(name).and_then(truthy).unwrap_or(default);
    Attributes {
        alpha: flag("alpha", true),
        depth: flag("depth", true),
        stencil: flag("stencil", false),
        antialias: flag("antialias", true),
        premultiplied_alpha: flag("premultipliedAlpha", true),
        preserve_drawing_buffer: flag("preserveDrawingBuffer", false),
    }
}

fn listen(state: &mut State, gpu: &Arc<crate::gpu::Gpu>) {
    if state.listener.as_ref().is_some_and(|(held, _)| !Arc::ptr_eq(held, gpu))
        && let Some((held, id)) = state.listener.take()
    {
        held.forget_lost(id);
    }
    if state.listener.is_some() {
        return;
    }
    let Some(lost) = state.lost.clone() else { return };
    let listener = gpu.on_lost(move |_| {
        let notify = lost.clone();
        lost.call_with(move || all_lost(&notify), || {});
    });
    state.listener = Some((gpu.clone(), listener));
}

fn all_lost(notify: &Callback) -> Option<Vec<Value>> {
    let ids: Vec<u32> = STATE.with(|s| {
        s.borrow_mut()
            .contexts
            .iter_mut()
            .filter(|(_, e)| !e.gl.lost)
            .map(|(id, e)| {
                e.gl.lose();
                *id
            })
            .collect()
    });
    for id in ids {
        notify.call(vec![id.into()]);
    }
    None
}

fn front_pixels(id: u32, post: &Post) -> Option<(u32, u32, Vec<u8>)> {
    let read = std::panic::catch_unwind(AssertUnwindSafe(|| {
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            let e = s.contexts.get_mut(&id)?;
            if e.gl.drawing_dirty() {
                present_entry(e, post);
            }
            e.gl.front_pixels()
        })
    }));
    read.ok().flatten()
}

fn pixels_value((width, height, rgba): (u32, u32, Vec<u8>)) -> Value {
    Value::Object(vec![("width", width.into()), ("height", height.into()), ("rgba", rgba.into())])
}

crate::host::binding::natives! { pub(crate) WEBGL:
    "create" => fn create(a) {
        let (node, webgl2, options) = (a.u32(0), a.bool(1), a.input(2));
        let (width, height) = (a.u32(3), a.u32(4));
        let Some(gpu) = crate::gpu::Gpu::shared().filter(|gpu| !gpu.gone()) else { return Ok(Value::Null) };
        let attrs = attributes(&options);
        let made = std::panic::catch_unwind(AssertUnwindSafe(|| Context::new(gpu.clone(), webgl2, attrs, width, height)));
        let Ok(gl) = made else { return Ok(Value::Null) };
        let id = STATE.with(|s| {
            let mut s = s.borrow_mut();
            listen(&mut s, &gpu);
            s.contexts.add(Entry { gl, node })
        });
        Ok(id.into())
    }
    "release" => fn release(a) {
        let id = a.u32(0);
        let entry = STATE.with(|s| s.borrow_mut().contexts.remove(&id));
        drop(entry);
        Ok(Value::Undefined)
    }
    "present" => fn present(a) {
        let (id, post) = (a.u32(0), a.post());
        let shown = std::panic::catch_unwind(AssertUnwindSafe(|| {
            STATE.with(|s| s.borrow_mut().contexts.get_mut(&id).is_some_and(|e| !e.gl.lost && present_entry(e, &post)))
        }));
        Ok(shown.unwrap_or(false).into())
    }
    "done" => fn done(a) {
        if let Some(gpu) = crate::gpu::Gpu::shared().filter(|gpu| !gpu.gone()) {
            let frame = gpu.frame();
            crate::webgl::submit::when_done(gpu, Box::new(move || frame.store(true, std::sync::atomic::Ordering::Release)));
        }
        Ok(Value::Undefined)
    }
    "inFlight" => fn in_flight(a) {
        Ok((crate::gpu::Gpu::frames_in_flight(a.u32(0) as usize) as u32).into())
    }
    "pixels" => fn pixels(a) {
        let (id, post) = (a.u32(0), a.post());
        Ok(front_pixels(id, &post).map_or(Value::Null, pixels_value))
    }
    "png" => fn png(a) {
        let (id, post) = (a.u32(0), a.post());
        let png = front_pixels(id, &post).and_then(|(w, h, rgba)| crate::render::encode_png(w, h, &rgba).map(|png| (w, h, png)));
        Ok(png.map_or(Value::Null, pixels_value))
    }
    "onLost" => fn on_lost(a) {
        if let Some(callback) = a.callback(0) {
            STATE.with(|s| s.borrow_mut().lost = Some(callback));
        }
        Ok(Value::Undefined)
    }
    "watch" => fn watch(a) {
        if let Some(callback) = a.callback(0) {
            crate::host::gpuwatch::watch(callback);
        }
        Ok(Value::Undefined)
    }
    "texImageSource" => fn tex_image_source(a) {
        let (context, target, level, internal, format, ty) = (uint(a, 0), uint(a, 1), int(a, 2), uint(a, 3), uint(a, 4), uint(a, 5));
        let kind = uint(a, 6);
        let source = matches!(kind, 0 | 2 | 3).then(|| uint(a, 7));
        let bitmap = matches!(kind, 2 | 3).then_some(kind == 3);
        let pixels = (kind == 1).then(|| (uint(a, 7), uint(a, 8), a.bytes(9).unwrap_or_default()));
        let sub = a.given(10).then(|| [int(a, 10), int(a, 11), int(a, 12)]);
        let post = a.post();
        let _ = std::panic::catch_unwind(AssertUnwindSafe(|| {
            STATE.with(|s| {
                let mut s = s.borrow_mut();
                let source = match (source, pixels) {
                    (Some(node), _) => source_of(node, &mut s.contexts, &post),
                    (_, Some((width, height, rgba))) => Some(TexSource::Cpu { width, height, rgba }),
                    _ => None,
                };
                let Some(entry) = s.contexts.get_mut(&context) else { return };
                match source {
                    Some(src) => entry.gl.tex_image_source(target, level, internal, format, ty, src, sub, bitmap),
                    None => entry.gl.error(crate::webgl::consts::INVALID_VALUE),
                }
            })
        }));
        Ok(Value::Undefined)
    }
    "resize" => fn resize(a) { on(a, "resize", |a, c| { let (w, h) = (uint(a, 1), uint(a, 2)); c.resize(w, h) }) }
    "drawingSize" => fn drawing_size(a) { on(a, "drawingSize", |a, c| { let (w, h) = c.drawing_size(); ids(vec![w, h]) }) }
    "supported" => fn supported(a) { on(a, "supported", |a, c| Value::from(c.supported_extensions().into_iter().map(String::from).collect::<Vec<_>>())) }
    "enableExtension" => fn enable_extension(a) { on(a, "enableExtension", |a, c| { let name = a.string(1); c.enable_extension(&name) }) }
    "loseContext" => fn lose_context(a) { on(a, "loseContext", |a, c| c.lose()) }
    "getError" => fn get_error(a) { on(a, "getError", |a, c| c.get_error()) }
    "enable" => fn enable(a) { on(a, "enable", |a, c| { let (cap, on) = (uint(a, 1), a.bool(2)); c.enable(cap, on) }) }
    "isEnabled" => fn is_enabled(a) { on(a, "isEnabled", |a, c| { let cap = uint(a, 1); c.is_enabled(cap) }) }
    "viewport" => fn viewport(a) { on(a, "viewport", |a, c| { let v = [int(a, 1), int(a, 2), int(a, 3), int(a, 4)]; c.viewport(v[0], v[1], v[2], v[3]) }) }
    "scissor" => fn scissor(a) { on(a, "scissor", |a, c| { let v = [int(a, 1), int(a, 2), int(a, 3), int(a, 4)]; c.scissor(v[0], v[1], v[2], v[3]) }) }
    "clearColor" => fn clear_color(a) {
        on(a, "clearColor", |a, c| {
            let v = [a.f64(1), a.f64(2), a.f64(3), a.f64(4)].map(|x| x as f32);
            c.clear_color(v[0], v[1], v[2], v[3])
        })
    }
    "clearDepth" => fn clear_depth(a) { on(a, "clearDepth", |a, c| { let d = a.f64(1) as f32; c.clear_depth(d) }) }
    "clearStencil" => fn clear_stencil(a) { on(a, "clearStencil", |a, c| { let s = int(a, 1); c.clear_stencil(s) }) }
    "colorMask" => fn color_mask(a) {
        on(a, "colorMask", |a, c| {
            let v = [a.bool(1), a.bool(2), a.bool(3), a.bool(4)];
            c.color_mask(v[0], v[1], v[2], v[3])
        })
    }
    "depthMask" => fn depth_mask(a) { on(a, "depthMask", |a, c| { let v = a.bool(1); c.depth_mask(v) }) }
    "depthFunc" => fn depth_func(a) { on(a, "depthFunc", |a, c| { let v = uint(a, 1); c.depth_func(v) }) }
    "depthRange" => fn depth_range(a) { on(a, "depthRange", |a, c| { let (n, f) = (a.f64(1) as f32, a.f64(2) as f32); c.depth_range(n, f) }) }
    "blendColor" => fn blend_color(a) {
        on(a, "blendColor", |a, c| {
            let v = [a.f64(1), a.f64(2), a.f64(3), a.f64(4)].map(|x| x as f32);
            c.blend_color(v[0], v[1], v[2], v[3])
        })
    }
    "blendEquation" => fn blend_equation(a) { on(a, "blendEquation", |a, c| { let (rgb, alpha) = (uint(a, 1), uint(a, 2)); c.blend_equation(rgb, alpha) }) }
    "blendFunc" => fn blend_func(a) {
        on(a, "blendFunc", |a, c| {
            let v = [uint(a, 1), uint(a, 2), uint(a, 3), uint(a, 4)];
            c.blend_func(v[0], v[1], v[2], v[3])
        })
    }
    "stencilFunc" => fn stencil_func(a) {
        on(a, "stencilFunc", |a, c| {
            let (face, func, r, m) = (uint(a, 1), uint(a, 2), int(a, 3), uint(a, 4));
            c.stencil_func(face, func, r, m)
        })
    }
    "stencilMask" => fn stencil_mask(a) { on(a, "stencilMask", |a, c| { let (face, m) = (uint(a, 1), uint(a, 2)); c.stencil_mask(face, m) }) }
    "stencilOp" => fn stencil_op(a) {
        on(a, "stencilOp", |a, c| {
            let v = [uint(a, 1), uint(a, 2), uint(a, 3), uint(a, 4)];
            c.stencil_op(v[0], v[1], v[2], v[3])
        })
    }
    "cullFace" => fn cull_face(a) { on(a, "cullFace", |a, c| { let v = uint(a, 1); c.cull_face(v) }) }
    "frontFace" => fn front_face(a) { on(a, "frontFace", |a, c| { let v = uint(a, 1); c.front_face(v) }) }
    "lineWidth" => fn line_width(a) { on(a, "lineWidth", |a, c| { let v = a.f64(1) as f32; c.line_width(v) }) }
    "polygonOffset" => fn polygon_offset(a) { on(a, "polygonOffset", |a, c| { let (f, u) = (a.f64(1) as f32, a.f64(2) as f32); c.polygon_offset(f, u) }) }
    "sampleCoverage" => fn sample_coverage(a) { on(a, "sampleCoverage", |a, c| { let (v, i) = (a.f64(1) as f32, a.bool(2)); c.sample_coverage(v, i) }) }
    "hint" => fn hint(a) { on(a, "hint", |a, c| { let (t, m) = (uint(a, 1), uint(a, 2)); c.hint(t, m) }) }
    "pixelStorei" => fn pixel_storei(a) { on(a, "pixelStorei", |a, c| { let (p, v) = (uint(a, 1), int(a, 2)); c.pixel_store(p, v) }) }
    "activeTexture" => fn active_texture(a) { on(a, "activeTexture", |a, c| { let u = uint(a, 1); c.active_texture(u) }) }
    "exists" => fn exists(a) { on(a, "exists", |a, c| { let id = uint(a, 1); c.exists(id) }) }
    "createBuffer" => fn create_buffer(a) { on(a, "createBuffer", |a, c| c.create_buffer()) }
    "deleteBuffer" => fn delete_buffer(a) { on(a, "deleteBuffer", |a, c| { let id = uint(a, 1); c.delete_buffer(id) }) }
    "bindBuffer" => fn bind_buffer(a) { on(a, "bindBuffer", |a, c| { let (t, id) = (uint(a, 1), handle(a, 2)); c.bind_buffer(t, id) }) }
    "bindBufferRange" => fn bind_buffer_range(a) {
        on(a, "bindBufferRange", |a, c| {
            let (t, i, id, off, size) = (uint(a, 1), uint(a, 2), handle(a, 3), long(a, 4), long(a, 5));
            c.bind_buffer_range(t, i, id, off.max(0) as u64, (size >= 0).then_some(size as u64))
        })
    }
    "bufferData" => fn buffer_data(a) {
        on(a, "bufferData", |a, c| {
            let (t, size, usage) = (uint(a, 1), long(a, 3), uint(a, 4));
            let size = size.max(0) as u64;
            a.read(2, |d| c.buffer_data(t, Some(d), size, usage)).unwrap_or_else(|| c.buffer_data(t, None, size, usage))
        })
    }
    "bufferSubData" => fn buffer_sub_data(a) {
        on(a, "bufferSubData", |a, c| {
            let (t, off) = (uint(a, 1), long(a, 2));
            if off < 0 || a.read(3, |d| c.buffer_sub_data(t, off as u64, d)).is_none() { c.error(crate::webgl::consts::INVALID_VALUE) }
        })
    }
    "copyBufferSubData" => fn copy_buffer_sub_data(a) {
        on(a, "copyBufferSubData", |a, c| {
            let v = [long(a, 3), long(a, 4), long(a, 5)];
            let (r, w) = (uint(a, 1), uint(a, 2));
            if v.iter().any(|x| *x < 0) {
                c.error(crate::webgl::consts::INVALID_VALUE)
            } else {
                c.copy_buffer_sub_data(r, w, v[0] as u64, v[1] as u64, v[2] as u64)
            }
        })
    }
    "getBufferSubData" => fn get_buffer_sub_data(a) {
        on(a, "getBufferSubData", |a, c| {
            let (t, off) = (uint(a, 1), long(a, 2));
            if off < 0 || a.write(3, |out| c.get_buffer_sub_data(t, off as u64, out)).is_none() { c.error(crate::webgl::consts::INVALID_VALUE) }
        })
    }
    "createTexture" => fn create_texture(a) { on(a, "createTexture", |a, c| c.create_texture()) }
    "deleteTexture" => fn delete_texture(a) { on(a, "deleteTexture", |a, c| { let id = uint(a, 1); c.delete_texture(id) }) }
    "bindTexture" => fn bind_texture(a) { on(a, "bindTexture", |a, c| { let (t, id) = (uint(a, 1), handle(a, 2)); c.bind_texture(t, id) }) }
    "texParameter" => fn tex_parameter(a) {
        on(a, "texParameter", |a, c| {
            let (t, p, v) = (uint(a, 1), uint(a, 2), a.f64(3) as f32);
            c.tex_parameter(t, p, v)
        })
    }
    "getTexParameter" => fn get_tex_parameter(a) { on(a, "getTexParameter", |a, c| { let (t, p) = (uint(a, 1), uint(a, 2)); c.get_tex_parameter(t, p) }) }
    "texImage" => fn tex_image(a) {
        on(a, "texImage", |a, c| {
            let v = [int(a, 2), int(a, 4), int(a, 5), int(a, 6), int(a, 7)];
            let (t, internal, f, ty) = (uint(a, 1), uint(a, 3), uint(a, 8), uint(a, 9));
            a.read(10, |d| c.tex_image(t, v[0], internal, v[1], v[2], v[3], v[4], f, ty, Some(d)))
                .unwrap_or_else(|| c.tex_image(t, v[0], internal, v[1], v[2], v[3], v[4], f, ty, None))
        })
    }
    "texSubImage" => fn tex_sub_image(a) {
        on(a, "texSubImage", |a, c| {
            let v = [int(a, 2), int(a, 3), int(a, 4), int(a, 5), int(a, 6), int(a, 7), int(a, 8)];
            let (t, f, ty) = (uint(a, 1), uint(a, 9), uint(a, 10));
            a.read(11, |d| c.tex_sub_image(t, v[0], v[1], v[2], v[3], v[4], v[5], v[6], f, ty, Some(d)))
                .unwrap_or_else(|| c.tex_sub_image(t, v[0], v[1], v[2], v[3], v[4], v[5], v[6], f, ty, None))
        })
    }
    "texStorage" => fn tex_storage(a) {
        on(a, "texStorage", |a, c| {
            let (t, l, i, w, h, d) = (uint(a, 1), int(a, 2), uint(a, 3), int(a, 4), int(a, 5), int(a, 6));
            c.tex_storage(t, l, i, w, h, d)
        })
    }
    "compressedTexImage" => fn compressed_tex_image(a) {
        on(a, "compressedTexImage", |a, c| {
            let (t, l, i, w, h, d) = (uint(a, 1), int(a, 2), uint(a, 3), int(a, 4), int(a, 5), int(a, 6));
            let sub = a.given(8).then(|| [int(a, 8), int(a, 9), int(a, 10)]);
            a.read(7, |data| c.compressed_tex_image(t, l, i, w, h, d, data, sub)).unwrap_or_else(|| c.compressed_tex_image(t, l, i, w, h, d, &[], sub))
        })
    }
    "copyTexImage" => fn copy_tex_image(a) {
        on(a, "copyTexImage", |a, c| {
            let (t, l, i) = (uint(a, 1), int(a, 2), uint(a, 3));
            let d = [int(a, 4), int(a, 5), int(a, 6)];
            let s = [int(a, 7), int(a, 8), int(a, 9), int(a, 10)];
            c.copy_tex_image(t, l, (i != 0).then_some(i), d, s)
        })
    }
    "generateMipmap" => fn generate_mipmap(a) { on(a, "generateMipmap", |a, c| { let t = uint(a, 1); c.generate_mipmap(t) }) }
    "createSampler" => fn create_sampler(a) { on(a, "createSampler", |a, c| c.create_sampler()) }
    "deleteSampler" => fn delete_sampler(a) { on(a, "deleteSampler", |a, c| { let id = uint(a, 1); c.delete_sampler(id) }) }
    "bindSampler" => fn bind_sampler(a) { on(a, "bindSampler", |a, c| { let (u, id) = (uint(a, 1), handle(a, 2)); c.bind_sampler(u, id) }) }
    "samplerParameter" => fn sampler_parameter(a) {
        on(a, "samplerParameter", |a, c| {
            let (s, p, v) = (uint(a, 1), uint(a, 2), a.f64(3) as f32);
            c.sampler_parameter(s, p, v)
        })
    }
    "getSamplerParameter" => fn get_sampler_parameter(a) {
        on(a, "getSamplerParameter", |a, c| {
            let (s, p) = (uint(a, 1), uint(a, 2));
            c.get_sampler_parameter(s, p)
        })
    }
    "createFramebuffer" => fn create_framebuffer(a) { on(a, "createFramebuffer", |a, c| c.create_framebuffer()) }
    "deleteFramebuffer" => fn delete_framebuffer(a) { on(a, "deleteFramebuffer", |a, c| { let id = uint(a, 1); c.delete_framebuffer(id) }) }
    "bindFramebuffer" => fn bind_framebuffer(a) { on(a, "bindFramebuffer", |a, c| { let (t, id) = (uint(a, 1), handle(a, 2)); c.bind_framebuffer(t, id) }) }
    "createRenderbuffer" => fn create_renderbuffer(a) { on(a, "createRenderbuffer", |a, c| c.create_renderbuffer()) }
    "deleteRenderbuffer" => fn delete_renderbuffer(a) { on(a, "deleteRenderbuffer", |a, c| { let id = uint(a, 1); c.delete_renderbuffer(id) }) }
    "bindRenderbuffer" => fn bind_renderbuffer(a) { on(a, "bindRenderbuffer", |a, c| { let (t, id) = (uint(a, 1), handle(a, 2)); c.bind_renderbuffer(t, id) }) }
    "renderbufferStorage" => fn renderbuffer_storage(a) {
        on(a, "renderbufferStorage", |a, c| {
            let (t, s, i, w, h) = (uint(a, 1), int(a, 2), uint(a, 3), int(a, 4), int(a, 5));
            c.renderbuffer_storage(t, s, i, w, h)
        })
    }
    "framebufferRenderbuffer" => fn framebuffer_renderbuffer(a) {
        on(a, "framebufferRenderbuffer", |a, c| {
            let (t, at, rt, id) = (uint(a, 1), uint(a, 2), uint(a, 3), handle(a, 4));
            c.framebuffer_renderbuffer(t, at, rt, id)
        })
    }
    "framebufferTexture" => fn framebuffer_texture(a) {
        on(a, "framebufferTexture", |a, c| {
            let (t, at, tt, id, l, layer) = (uint(a, 1), uint(a, 2), uint(a, 3), handle(a, 4), int(a, 5), int(a, 6));
            c.framebuffer_texture(t, at, tt, id, l, layer)
        })
    }
    "checkFramebufferStatus" => fn check_framebuffer_status(a) { on(a, "checkFramebufferStatus", |a, c| { let t = uint(a, 1); c.check_framebuffer_status(t) }) }
    "drawBuffers" => fn draw_buffers(a) {
        on(a, "drawBuffers", |a, c| {
            a.read_elements::<u32, _>(1, |v| c.draw_buffers(v)).unwrap_or_else(|| c.draw_buffers(&[]))
        })
    }
    "readBuffer" => fn read_buffer(a) { on(a, "readBuffer", |a, c| { let s = uint(a, 1); c.read_buffer(s) }) }
    "blitFramebuffer" => fn blit_framebuffer(a) {
        on(a, "blitFramebuffer", |a, c| {
            let s = [int(a, 1), int(a, 2), int(a, 3), int(a, 4)];
            let d = [int(a, 5), int(a, 6), int(a, 7), int(a, 8)];
            let (m, f) = (uint(a, 9), uint(a, 10));
            c.blit_framebuffer(s, d, m, f)
        })
    }
    "createShader" => fn create_shader(a) { on(a, "createShader", |a, c| { let t = uint(a, 1); c.create_shader(t) }) }
    "shaderSource" => fn shader_source(a) { on(a, "shaderSource", |a, c| { let (id, src) = (uint(a, 1), a.string(2)); c.shader_source(id, &src) }) }
    "getShaderSource" => fn get_shader_source(a) { on(a, "getShaderSource", |a, c| { let id = uint(a, 1); c.get_shader_source(id) }) }
    "compileShader" => fn compile_shader(a) { on(a, "compileShader", |a, c| { let id = uint(a, 1); c.compile_shader(id) }) }
    "shaderInfoLog" => fn shader_info_log(a) { on(a, "shaderInfoLog", |a, c| { let id = uint(a, 1); c.shader_info_log(id) }) }
    "deleteShader" => fn delete_shader(a) { on(a, "deleteShader", |a, c| { let id = uint(a, 1); c.delete_shader(id) }) }
    "createProgram" => fn create_program(a) { on(a, "createProgram", |a, c| c.create_program()) }
    "attachShader" => fn attach_shader(a) { on(a, "attachShader", |a, c| { let (p, s) = (uint(a, 1), uint(a, 2)); c.attach_shader(p, s) }) }
    "detachShader" => fn detach_shader(a) { on(a, "detachShader", |a, c| { let (p, s) = (uint(a, 1), uint(a, 2)); c.detach_shader(p, s) }) }
    "attachedShaders" => fn attached_shaders(a) { on(a, "attachedShaders", |a, c| { let p = uint(a, 1); c.attached_shaders(p) }) }
    "bindAttribLocation" => fn bind_attrib_location(a) {
        on(a, "bindAttribLocation", |a, c| {
            let (p, i, n) = (uint(a, 1), uint(a, 2), a.string(3));
            c.bind_attrib_location(p, i, &n)
        })
    }
    "linkProgram" => fn link_program(a) { on(a, "linkProgram", |a, c| { let p = uint(a, 1); c.link_program(p) }) }
    "programInfoLog" => fn program_info_log(a) { on(a, "programInfoLog", |a, c| { let p = uint(a, 1); c.program_info_log(p) }) }
    "useProgram" => fn use_program(a) { on(a, "useProgram", |a, c| { let p = handle(a, 1); c.use_program(p); c.current_program() == p }) }
    "activeAttribCount" => fn active_attrib_count(a) { on(a, "activeAttribCount", |a, c| { let p = uint(a, 1); c.active_attrib_count(p) }) }
    "error" => fn error(a) { on(a, "error", |a, c| { let e = uint(a, 1); c.error(e) }) }
    "deleteProgram" => fn delete_program(a) { on(a, "deleteProgram", |a, c| { let p = uint(a, 1); c.delete_program(p) }) }
    "validateProgram" => fn validate_program(a) { on(a, "validateProgram", |a, c| { let p = uint(a, 1); c.validate_program(p) }) }
    "programSerial" => fn program_serial(a) { on(a, "programSerial", |a, c| { let p = uint(a, 1); c.program_serial(p) as f64 }) }
    "attribLocation" => fn attrib_location(a) { on(a, "attribLocation", |a, c| { let (p, n) = (uint(a, 1), a.string(2)); c.attrib_location(p, &n) }) }
    "activeAttrib" => fn active_attrib(a) { on(a, "activeAttrib", |a, c| { let (p, i) = (uint(a, 1), uint(a, 2)); c.active_attrib(p, i) }) }
    "activeUniform" => fn active_uniform(a) { on(a, "activeUniform", |a, c| { let (p, i) = (uint(a, 1), uint(a, 2)); c.active_uniform(p, i) }) }
    "activeUniformCount" => fn active_uniform_count(a) { on(a, "activeUniformCount", |a, c| { let p = uint(a, 1); c.active_uniform_count(p) }) }
    "uniformLocation" => fn uniform_location(a) {
        on(a, "uniformLocation", |a, c| {
            let (p, n) = (uint(a, 1), a.string(2));
            c.uniform_location(p, &n).map_or(-1, |l| l as i32)
        })
    }
    "uniform" => fn uniform(a) { on(a, "uniform", |a, c|     {
            let (program, location, serial, kind, n, m, transpose) = (handle(a, 1), uint(a, 2), a.f64(3) as u64, uint(a, 4), uint(a, 5), uint(a, 6), a.bool(7));
            let setter = setter(kind, n, m);
            a.read(8, |data| c.uniform(program, location, serial, setter, transpose, data))
                .unwrap_or_else(|| c.uniform(program, location, serial, setter, transpose, &[]))
        }) }
    "getUniform" => fn get_uniform(a) {
        on(a, "getUniform", |a, c| {
            let (p, l, s) = (uint(a, 1), uint(a, 2), a.f64(3) as u64);
            match c.get_uniform(p, l, s) { Some((t, v)) => uniform_value(t, v), None => Value::Null }
        })
    }
    "uniformBlockIndex" => fn uniform_block_index(a) {
        on(a, "uniformBlockIndex", |a, c| {
            let (p, n) = (uint(a, 1), a.string(2));
            c.uniform_block_index(p, &n)
        })
    }
    "uniformBlockBinding" => fn uniform_block_binding(a) {
        on(a, "uniformBlockBinding", |a, c| {
            let (p, i, b) = (uint(a, 1), uint(a, 2), uint(a, 3));
            c.uniform_block_binding(p, i, b)
        })
    }
    "blockInfo" => fn block_info(a) {
        on(a, "blockInfo", |a, c| {
            let (p, i) = (uint(a, 1), uint(a, 2));
            match c.block_info(p, i) { Some(b) => block(b), None => Value::Null }
        })
    }
    "blockMember" => fn block_member(a) {
        on(a, "blockMember", |a, c| {
            let (p, i) = (uint(a, 1), uint(a, 2));
            match c.block_member(p, i) { Some(m) => member(m), None => Value::Null }
        })
    }
    "uniformIndices" => fn uniform_indices(a) {
        on(a, "uniformIndices", |a, c| {
            let p = uint(a, 1);
            let names = a.strings(2).unwrap_or_default();
            c.uniform_indices(p, &names).map_or(Value::Null, ids)
        })
    }
    "fragDataLocation" => fn frag_data_location(a) { on(a, "fragDataLocation", |a, c| { let (p, n) = (uint(a, 1), a.string(2)); c.frag_data_location(p, &n) }) }
    "transformFeedbackVaryings" => fn transform_feedback_varyings(a) {
        on(a, "transformFeedbackVaryings", |a, c| {
            let p = uint(a, 1);
            let names = a.strings(2).unwrap_or_default();
            let m = uint(a, 3);
            c.transform_feedback_varyings(p, names, m)
        })
    }
    "createVertexArray" => fn create_vertex_array(a) { on(a, "createVertexArray", |a, c| c.create_vertex_array()) }
    "deleteVertexArray" => fn delete_vertex_array(a) { on(a, "deleteVertexArray", |a, c| { let id = uint(a, 1); c.delete_vertex_array(id) }) }
    "bindVertexArray" => fn bind_vertex_array(a) { on(a, "bindVertexArray", |a, c| { let id = handle(a, 1); c.bind_vertex_array(id) }) }
    "isVertexArray" => fn is_vertex_array(a) { on(a, "isVertexArray", |a, c| { let id = uint(a, 1); c.is_vertex_array(id) }) }
    "vertexAttribPointer" => fn vertex_attrib_pointer(a) {
        on(a, "vertexAttribPointer", |a, c| {
            let (i, s, t, n, st, o, int) = (uint(a, 1), int(a, 2), uint(a, 3), a.bool(4), int(a, 5), long(a, 6), a.bool(7));
            c.vertex_attrib_pointer(i, s, t, n, st, o, int)
        })
    }
    "enableVertexAttrib" => fn enable_vertex_attrib(a) {
        on(a, "enableVertexAttrib", |a, c| {
            let (i, on) = (uint(a, 1), a.bool(2));
            c.enable_vertex_attrib(i, on)
        })
    }
    "vertexAttribDivisor" => fn vertex_attrib_divisor(a) {
        on(a, "vertexAttribDivisor", |a, c| {
            let (i, d) = (uint(a, 1), uint(a, 2));
            c.vertex_attrib_divisor(i, d)
        })
    }
    "vertexAttrib" => fn vertex_attrib(a) { on(a, "vertexAttrib", |a, c|     {
            let (i, kind) = (uint(a, 1), uint(a, 2));
            let v = [a.f64(3), a.f64(4), a.f64(5), a.f64(6)];
            let g = match kind {
                1 => crate::webgl::state::Generic::Int(v.map(|x| x as i32)),
                2 => crate::webgl::state::Generic::Uint(v.map(|x| x as u32)),
                _ => crate::webgl::state::Generic::Float(v.map(|x| x as f32)),
            };
            c.vertex_attrib(i, g)
        }) }
    "vertexAttribState" => fn vertex_attrib_state(a) {
        on(a, "vertexAttribState", |a, c| {
            let i = uint(a, 1);
            match c.vertex_attrib_state(i) { Some((at, g)) => attrib(at, g), None => Value::Null }
        })
    }
    "draw" => fn draw(a) {
        on(a, "draw", |a, c| {
            let (m, f, n, inst, ty, off) = (uint(a, 1), int(a, 2), int(a, 3), int(a, 4), uint(a, 5), long(a, 6));
            c.draw(m, f, n, inst, (ty != 0).then_some((ty, off)))
        })
    }
    "clear" => fn clear_bits(a) { on(a, "clear", |a, c| { let m = uint(a, 1); c.clear(m) }) }
    "clearBuffer" => fn clear_buffer(a) {
        on(a, "clearBuffer", |a, c| {
            let (b, d, kind) = (uint(a, 1), int(a, 2), uint(a, 3));
            let color = a.read(4, |v| color_of(kind, v)).unwrap_or_else(|| color_of(kind, &[]));
            let (depth, stencil) = (a.f64(5) as f32, int(a, 6));
            c.clear_buffer(b, d, color, depth, stencil)
        })
    }
    "readPixels" => fn read_pixels(a) {
        on(a, "readPixels", |a, c| {
            let (x, y, w, h, f, ty) = (int(a, 1), int(a, 2), int(a, 3), int(a, 4), uint(a, 5), uint(a, 6));
            if a.write(7, |out| c.read_pixels(x, y, w, h, f, ty, out)).is_none() { c.error(crate::webgl::consts::INVALID_VALUE) }
        })
    }
    "parameter" => fn parameter(a) { on(a, "parameter", |a, c| { let p = uint(a, 1); c.parameter(p) }) }
    "indexedParameter" => fn indexed_parameter(a) { on(a, "indexedParameter", |a, c| { let (p, i) = (uint(a, 1), uint(a, 2)); c.indexed_parameter(p, i) }) }
    "bufferParameter" => fn buffer_parameter(a) { on(a, "bufferParameter", |a, c| { let (t, p) = (uint(a, 1), uint(a, 2)); c.buffer_parameter(t, p) }) }
    "renderbufferParameter" => fn renderbuffer_parameter(a) { on(a, "renderbufferParameter", |a, c| { let p = uint(a, 2); c.renderbuffer_parameter(p) }) }
    "attachmentParameter" => fn attachment_parameter(a) {
        on(a, "attachmentParameter", |a, c| {
            let (t, at, p) = (uint(a, 1), uint(a, 2), uint(a, 3));
            c.attachment_parameter(t, at, p)
        })
    }
    "createQuery" => fn create_query(a) { on(a, "createQuery", |a, c| c.create_query()) }
    "deleteQuery" => fn delete_query(a) { on(a, "deleteQuery", |a, c| { let id = uint(a, 1); c.delete_query(id) }) }
    "beginQuery" => fn begin_query(a) { on(a, "beginQuery", |a, c| { let (t, id) = (uint(a, 1), uint(a, 2)); c.begin_query(t, id) }) }
    "endQuery" => fn end_query(a) { on(a, "endQuery", |a, c| { let t = uint(a, 1); c.end_query(t) }) }
    "queryResult" => fn query_result(a) {
        on(a, "queryResult", |a, c| {
            let (id, p) = (uint(a, 1), uint(a, 2));
            c.query_result(id, p).map_or(Value::Null, |v| Value::Number(v as f64))
        })
    }
    "fenceSync" => fn fence_sync(a) { on(a, "fenceSync", |a, c| c.fence_sync()) }
    "deleteSync" => fn delete_sync(a) { on(a, "deleteSync", |a, c| { let id = uint(a, 1); c.delete_sync(id) }) }
    "syncStatus" => fn sync_status(a) { on(a, "syncStatus", |a, c| { let id = uint(a, 1); c.sync_status(id).map_or(Value::Null, Value::Bool) }) }
    "createTransformFeedback" => fn create_transform_feedback(a) { on(a, "createTransformFeedback", |a, c| c.create_transform_feedback()) }
    "deleteTransformFeedback" => fn delete_transform_feedback(a) {
        on(a, "deleteTransformFeedback", |a, c| {
            let id = uint(a, 1);
            c.delete_transform_feedback(id)
        })
    }
    "bindTransformFeedback" => fn bind_transform_feedback(a) { on(a, "bindTransformFeedback", |a, c| { let id = handle(a, 1); c.bind_transform_feedback(id) }) }
    "beginTransformFeedback" => fn begin_transform_feedback(a) { on(a, "beginTransformFeedback", |a, c| c.begin_transform_feedback()) }
    "flush" => fn flush(a) { on(a, "flush", |a, c| { c.submit(); }) }
}
