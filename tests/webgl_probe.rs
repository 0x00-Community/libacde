use acde::webgl::consts::*;
use acde::webgl::{Attributes, Context};
fn floats(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|f| f.to_le_bytes()).collect()
}

#[test]
fn interleaved_attributes_use_their_own_offsets() {
    let gpu = acde::gpu::Gpu::open("interleaved attributes").unwrap().2;
    let draw = |swap| {
        let mut gl = Context::new(gpu.clone(), false, Attributes { antialias: false, ..Default::default() }, 64, 64);
        let v = gl.create_shader(VERTEX_SHADER).unwrap();
        gl.shader_source(v, "attribute vec2 p; attribute vec3 c; varying vec3 v; void main() { v = c; gl_Position = vec4(p, 0.0, 1.0); }");
        gl.compile_shader(v);
        assert_eq!(gl.shader_info_log(v).unwrap(), "", "vertex shader");
        let f = gl.create_shader(FRAGMENT_SHADER).unwrap();
        gl.shader_source(f, "precision mediump float; varying vec3 v; void main() { gl_FragColor = vec4(v, 1.0); }");
        gl.compile_shader(f);
        assert_eq!(gl.shader_info_log(f).unwrap(), "", "fragment shader");
        let p = gl.create_program();
        gl.attach_shader(p, v);
        gl.attach_shader(p, f);
        gl.link_program(p);
        assert_eq!(gl.program_info_log(p).unwrap(), "", "program link");
        gl.use_program(Some(p));
        let (pl, cl) = (gl.attrib_location(p, "p"), gl.attrib_location(p, "c"));
        assert!(pl >= 0 && cl >= 0 && pl != cl, "attribute locations: {pl} and {cl}");
        let n = 5;
        let mut data = vec![0f32; 3 * n];
        for (i, (pos, col)) in [([-1.0, -1.0], [1.0, 0.0, 0.0]), ([1.0, -1.0], [0.0, 1.0, 0.0]), ([-1.0, 1.0], [0.0, 0.0, 1.0])].iter().enumerate() {
            if swap {
                data[i * n + 3..i * n + 5].copy_from_slice(pos);
                data[i * n..i * n + 3].copy_from_slice(col);
            } else {
                data[i * n..i * n + 2].copy_from_slice(pos);
                data[i * n + 2..i * n + 5].copy_from_slice(col);
            }
        }
        let b = gl.create_buffer();
        gl.bind_buffer(ARRAY_BUFFER, Some(b));
        gl.buffer_data(ARRAY_BUFFER, Some(&floats(&data)), 0, STATIC_DRAW);
        let (pl, cl) = (pl as u32, cl as u32);
        gl.vertex_attrib_pointer(pl, 2, FLOAT, false, 20, if swap { 12 } else { 0 }, false);
        gl.vertex_attrib_pointer(cl, 3, FLOAT, false, 20, if swap { 0 } else { 8 }, false);
        gl.enable_vertex_attrib(pl, true);
        gl.enable_vertex_attrib(cl, true);
        gl.draw(TRIANGLES, 0, 3, 1, None);
        let pixels = [(1, 1), (60, 1), (1, 59)].map(|(x, y)| {
            let mut pixel = [0; 4];
            gl.read_pixels(x, y, 1, 1, RGBA, UNSIGNED_BYTE, &mut pixel);
            pixel
        });
        assert_eq!(gl.get_error(), NO_ERROR, "draw and readback, swap={swap}");
        pixels
    };

    let pixels = draw(false);
    for (channel, pixel) in pixels.iter().enumerate() {
        assert_eq!(pixel[3], 255, "corner {channel}: {pixel:?}");
        assert!(pixel[channel] > 220, "corner {channel}: {pixel:?}");
        assert!(pixel[..3].iter().enumerate().all(|(i, value)| i == channel || *value < 32), "corner {channel}: {pixel:?}");
    }
    assert_eq!(draw(true), pixels, "reordering the attributes must not change the triangle");
}
