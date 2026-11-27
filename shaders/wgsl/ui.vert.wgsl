// The UI vertex shader for WebGPU (rf-webgpu). One instance is one quad (see
// rf-render::gpu::Instance). It draws 4 vertices per instance as a triangle
// strip. All positions are device pixels, y down, origin top left.
//
// This is shaders/ui.vert, translated by hand. Keep the two in sync: a
// change in one must be made in the other. `cargo test -p rf-d3d12`
// (tests/shader_sync.rs) checks that both files have the same functions
// and constants.
//
// What differs from the GLSL, and why:
//   - the push constant        a uniform buffer (binding 1 of group 0):
//                              WebGPU has no push constants
//   - colors                   read as bytes in memory order (B G R A) and
//                              turned with `.bgra`: not every browser has
//                              the vertex format `unorm8x4-bgra` yet
//   - `out` variables          the struct `Varyings`
//   - clip space               y points up in WebGPU, so y is flipped
//                              (in `main` and in `perspective_corner`)

struct Push {
    viewport: vec2f, // target size in pixels
}

// The clip and the transform of a group of instances (rf-render::gpu::Clip).
// "Local pixels" are the pixels before the transform.
struct Clip {
    bounds: vec4f,      // device pixels: x0 y0 x1 y1
    round: vec4f,       // x0 y0 x1 y1 of the rounded clip, in the pixels it was pushed in
    local: vec4f,       // local pixels: the clips inside the transform
    transform: vec4f,   // local to device pixels: a b c d
    rest: vec4f,        // x y = e f of the transform, z = corner radius of `round`, w = i of the transform (1 in 2D), 0 without one
    round_space: vec4f, // device pixels to the pixels of `round`: a b c d
    round_rest: vec4f,  // x y = e f of `round_space`, z w = g h of the transform (perspective, 0 in 2D)
}

@group(0) @binding(0) var<storage, read> clips: array<Clip>;
@group(0) @binding(1) var<uniform> push: Push;

struct Instance {
    @builtin(vertex_index) vertex: u32,
    @location(0) rect: vec4f,      // x0 y0 x1 y1
    @location(1) shape: vec2f,     // corner radius, border width
    @location(2) color0: vec4f,    // straight alpha, as b g r a
    @location(3) color1: vec4f,
    @location(4) border: vec4f,
    @location(5) clip_kind: vec2u, // clip index, kind
    @location(6) uv: vec2u,        // top left texel in the atlas page
}

struct Varyings {
    @builtin(position) position: vec4f,
    @location(0) @interpolate(flat) rect: vec4f,
    @location(1) @interpolate(flat) shape: vec2f,
    @location(2) @interpolate(flat) color0: vec4f, // premultiplied from here on
    @location(3) @interpolate(flat) color1: vec4f,
    @location(4) @interpolate(flat) border: vec4f,
    @location(5) @interpolate(flat) clip_bounds: vec4f,
    @location(6) @interpolate(flat) clip_round: vec4f,
    @location(7) @interpolate(flat) clip_radius: f32,
    @location(8) @interpolate(flat) kind: u32,
    @location(9) @interpolate(flat) texel: vec2i, // add the pixel position to get the texel
}

const KIND_RECT: u32 = 0u;
const KIND_LAYER: u32 = 6u;           // an effect instance (and KIND_BLUR = 7): see ui.frag.wgsl
const KIND_LOCAL: u32 = 0x100u;       // the instance is in local pixels
const KIND_TRANSFORMED: u32 = 0x200u; // the group has a transform (set here for the fragment shader)
const CLIP_SHIFT: u32 = 16u;          // with a transform, the clip index sits above the kind

fn premultiply(c: vec4f) -> vec4f {
    return vec4f(c.rgb * c.a, c.a);
}

// A corner of a shape inside a transform with perspective (a 3D transform):
// the point on screen is (x', y') / w. The position goes out with its w, so
// the GPU cuts what is behind the eye. `local` is the corner in local
// pixels and `out_dir` (-1 or 1 each way) says which corner it is: every
// edge is pushed out by one pixel on screen, as without perspective.
fn perspective_corner(local: vec2f, out_dir: vec2f, clip: Clip) -> vec4f {
    let ax = clip.transform.xy;
    let ay = clip.transform.zw;
    let persp = clip.round_rest.zw;
    var h = ax * local.x + ay * local.y + clip.rest.xy; // x' y'
    let w = dot(persp, local) + clip.rest.w;
    let safe = select(w, 1e-6, abs(w) < 1e-6);
    // where the local x and y axes go on screen at this corner
    let at = h / safe;
    let ux = normalize((ax - at * persp.x) / safe);
    let uy = normalize((ay - at * persp.y) / safe);
    let k = 1.0 / max(abs(ux.x * uy.y - ux.y * uy.x), 0.1);
    h += (ux * out_dir.x + uy * out_dir.y) * (k * w);
    let ndc = h / push.viewport * 2.0 - w;
    return vec4f(ndc.x, -ndc.y, 0.0, w); // WebGPU's y points up
}

@vertex
fn main(in: Instance) -> Varyings {
    let clip = clips[in.clip_kind.x];
    var out: Varyings;
    out.rect = in.rect;
    out.shape = in.shape;
    out.color0 = premultiply(in.color0.bgra);
    out.color1 = premultiply(in.color1.bgra);
    out.border = premultiply(in.border.bgra);
    out.clip_bounds = clip.bounds;
    out.clip_round = clip.round;
    out.clip_radius = clip.rest.z;
    let kind = in.clip_kind.y;
    // Without a transform the fragment shader gets what it always got. With
    // one it reads the rest from the clip table itself.
    out.kind = select(kind, kind | KIND_TRANSFORMED | (in.clip_kind.x << CLIP_SHIFT), clip.rest.w != 0.0);
    // An effect instance has no sprite: its two numbers go on as they are.
    out.texel = select(vec2i(in.uv) - vec2i(in.rect.xy), vec2i(in.uv), (kind & 0xFFu) >= KIND_LAYER);

    let corner = vec2f(f32(in.vertex & 1u), f32(in.vertex >> 1u));
    var pos: vec2f;
    if ((kind & KIND_LOCAL) == 0u) {
        // A rectangle can cover part of a pixel whose center is outside it, so
        // its quad grows by half a pixel (so does a layer's). Sprites sit on whole pixels.
        let grow = select(0.0, 0.5, kind == KIND_RECT || kind == KIND_LAYER);
        pos = mix(in.rect.xy - grow, in.rect.zw + grow, corner);
    } else {
        // Move the corner with the transform, then push every edge out by one
        // pixel: soft edges and filtered sprites reach past the shape.
        let local = mix(in.rect.xy, in.rect.zw, corner);
        let ax = clip.transform.xy; // where the local x and y axes go
        let ay = clip.transform.zw;
        let ux = normalize(ax);
        let uy = normalize(ay);
        let k = 1.0 / max(abs(ux.x * uy.y - ux.y * uy.x), 0.1); // more when the axes lean together
        let out_dir = corner * 2.0 - 1.0;
        pos = ax * local.x + ay * local.y + clip.rest.xy + (ux * out_dir.x + uy * out_dir.y) * k;
        let persp = clip.round_rest.zw;
        if (any(persp != vec2f(0.0))) {
            out.position = perspective_corner(local, out_dir, clip);
            return out;
        }
    }
    let ndc = pos / push.viewport * 2.0 - 1.0;
    out.position = vec4f(ndc.x, -ndc.y, 0.0, 1.0);
    return out;
}
