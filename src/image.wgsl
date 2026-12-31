// One rectangle of an image, blended over the text.
struct Params {
    dst: vec4<f32>,     // x, y, width, height in pixels
    src: vec4<f32>,     // u0, v0, u1, v1
    screen: vec2<f32>,
}
var<immediate> p: Params;
@group(0) @binding(0) var image: texture_2d<f32>;
@group(0) @binding(1) var filtering: sampler;

struct Vertex {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs(@builtin(vertex_index) i: u32) -> Vertex {
    let corner = vec2<f32>(f32(i & 1u), f32(i >> 1u));
    let px = p.dst.xy + corner * p.dst.zw;
    return Vertex(vec4<f32>(px / p.screen * 2.0 - 1.0, 0.0, 1.0), mix(p.src.xy, p.src.zw, corner));
}

@fragment
fn fs(v: Vertex) -> @location(0) vec4<f32> {
    return textureSample(image, filtering, v.uv);
}
