// A picture blended over the window (`texture.rs`). The pipeline's blending makes
// `2 * backdrop * colour` of what is written here, so half grey changes nothing.
//
// iced sets the render pass viewport to the primitive's bounds, so the quad covers clip space.

struct View {
    // The part of the picture shown; past 0 and 1 it repeats.
    uv_min: vec2<f32>,
    uv_max: vec2<f32>,
    opacity: f32,
    pad: f32,
    pad_end: vec2<f32>,
};

@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var repeating: sampler;
@group(0) @binding(2) var<uniform> view: View;

struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

// A triangle strip of four vertices: (0, 0), (1, 0), (0, 1), (1, 1), top left first.
@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VertexOut {
    let corner = vec2<f32>(f32(index & 1u), f32(index >> 1u));
    var out: VertexOut;
    out.position = vec4<f32>(corner.x * 2.0 - 1.0, 1.0 - corner.y * 2.0, 0.0, 1.0);
    out.uv = mix(view.uv_min, view.uv_max, corner);
    return out;
}

fn factor(uv: vec2<f32>) -> vec3<f32> {
    let texel = textureSampleLevel(picture, repeating, uv, 0.0);
    return mix(vec3<f32>(0.5), texel.rgb, texel.a * view.opacity);
}

// A target whose format stores colours as they are (iced with `web-colors`, the client's
// build): CSS blends these values too.
@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
    return vec4<f32>(factor(in.uv), 1.0);
}

// An sRGB target blends in linear light, where the same change of a colour takes about the
// factor's 2.2nd power.
@fragment
fn fs_main_srgb(in: VertexOut) -> @location(0) vec4<f32> {
    let linear = 0.5 * pow(2.0 * factor(in.uv), vec3<f32>(2.2));
    return vec4<f32>(min(linear, vec3<f32>(1.0)), 1.0);
}
