// The video widget's shader (Screen share spec §8.2): an I420 frame in three R8Unorm textures
// (Y at full size, U and V at half size), sampled bilinearly and converted to RGB with BT.601
// limited range exactly as libyuv's `I420ToARGB` (`kYuvI601Constants`, `YuvPixel` in
// `row_common.cc`), the arithmetic of `flaxative_video::convert`.
//
// iced sets the render pass viewport to the primitive's bounds, so the quad covers clip space
// and `view.uv` picks the part of the frame to show (all of it for `Fit::Contain`, the middle
// for `Fit::Cover`). A mirrored draw swaps `uv_min.x` and `uv_max.x`: the left of the quad
// samples the right of the frame. The rest of `view` is a theme's `filter` and `opacity`, and
// leaves every other video as it is.

struct View {
    uv_min: vec2<f32>,
    uv_max: vec2<f32>,
    // The blur's standard deviation as a share of the frame's sides (`fs_blur`).
    blur: vec2<f32>,
    brightness: f32,
    opacity: f32,
};

@group(0) @binding(0) var plane_y: texture_2d<f32>;
@group(0) @binding(1) var plane_u: texture_2d<f32>;
@group(0) @binding(2) var plane_v: texture_2d<f32>;
@group(0) @binding(3) var planes: sampler;

@group(1) @binding(0) var<uniform> view: View;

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

// libyuv's BT.601 limited range in its own fixed point: Y gain 18997 / 2^16 per 0x0101 * Y,
// chroma coefficients in 1/64 of a level. Inputs and output in levels (0 to 255).
fn yuv_to_rgb(y: f32, u: f32, v: f32) -> vec3<f32> {
    let y1 = y * 257.0 * 18997.0 / 65536.0;
    let r = y1 + v * 102.0 - 14216.0;
    let g = y1 + 8696.0 - (u * 25.0 + v * 52.0);
    let b = y1 + u * 128.0 - 17544.0;
    return clamp(vec3<f32>(r, g, b) / 64.0, vec3<f32>(0.0), vec3<f32>(255.0));
}

fn sample_yuv(uv: vec2<f32>) -> vec3<f32> {
    return vec3<f32>(
        textureSampleLevel(plane_y, planes, uv, 0.0).r,
        textureSampleLevel(plane_u, planes, uv, 0.0).r,
        textureSampleLevel(plane_v, planes, uv, 0.0).r,
    );
}

// A Gaussian of 7 by 7 samples, 0.8 standard deviations apart.
fn blurred_yuv(uv: vec2<f32>) -> vec3<f32> {
    var sum = vec3<f32>(0.0);
    var weights = 0.0;
    for (var row = -3; row <= 3; row++) {
        for (var column = -3; column <= 3; column++) {
            let offset = vec2<f32>(f32(column), f32(row)) * 0.8;
            let weight = exp(-0.5 * dot(offset, offset));
            sum += sample_yuv(uv + offset * view.blur) * weight;
            weights += weight;
        }
    }
    return sum / weights;
}

struct BlurredOut {
    @location(0) y: f32,
    @location(1) u: f32,
    @location(2) v: f32,
};

// Once for each new frame: its planes blurred into three others, which are then drawn as any
// frame is.
@fragment
fn fs_blur(in: VertexOut) -> BlurredOut {
    let yuv = blurred_yuv(in.uv);
    return BlurredOut(yuv.x, yuv.y, yuv.z);
}

fn sample_rgb(uv: vec2<f32>) -> vec3<f32> {
    let yuv = sample_yuv(uv) * 255.0;
    let rgb = yuv_to_rgb(yuv.x, yuv.y, yuv.z) / 255.0;
    return min(rgb * view.brightness, vec3<f32>(1.0));
}

// A target whose format stores colours as they are (iced with `web-colors`, the client's
// build): the shader writes sRGB values.
@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
    return vec4<f32>(sample_rgb(in.uv), view.opacity);
}

// An sRGB target encodes on write, so the shader hands it linear values.
@fragment
fn fs_main_srgb(in: VertexOut) -> @location(0) vec4<f32> {
    let c = sample_rgb(in.uv);
    let linear = select(
        pow((c + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4)),
        c / 12.92,
        c <= vec3<f32>(0.04045),
    );
    return vec4<f32>(linear, view.opacity);
}
