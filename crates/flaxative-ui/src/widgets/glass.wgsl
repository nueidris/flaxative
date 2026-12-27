// What is behind a popup, blurred (`glass.rs`): `fs_shrink` averages the window's pixels under the
// popup into fewer, `fs_across` and `fs_down` are a Gaussian in two passes, and `fs_show` draws the
// result inside the popup's corners. As in CSS, only what is under the popup takes part, mirrored
// at its edges, and colours are mixed as they are stored.

struct Pane {
    // The popup in the window's pixels: left, top, right, bottom.
    area: vec4<f32>,
    // The radii of its corners, from the top left one clockwise.
    corners: vec4<f32>,
    // How many of the window's pixels go into one that is blurred, along each side.
    reduced: f32,
    // The standard deviation, in pixels that are blurred.
    deviation: f32,
    brightness: f32,
    pad: f32,
};

@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var smoothly: sampler;
@group(0) @binding(2) var<uniform> pane: Pane;

// A triangle strip of four vertices over the whole of clip space.
@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let corner = vec2<f32>(f32(index & 1u), f32(index >> 1u));
    return vec4<f32>(corner.x * 2.0 - 1.0, 1.0 - corner.y * 2.0, 0.0, 1.0);
}

fn origin() -> vec2<f32> {
    return max(floor(pane.area.xy), vec2<f32>(0.0));
}

@fragment
fn fs_shrink(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let end = min(vec2<i32>(ceil(pane.area.zw)), vec2<i32>(textureDimensions(source)));
    let first = vec2<i32>(origin() + floor(at.xy) * pane.reduced);
    let side = i32(pane.reduced);
    var sum = vec3<f32>(0.0);
    for (var row = 0; row < side; row++) {
        for (var column = 0; column < side; column++) {
            let texel = min(first + vec2<i32>(column, row), end - 1);
            sum += textureLoad(source, texel, 0).rgb;
        }
    }
    return vec4<f32>(sum / f32(side * side), 1.0);
}

fn mirrored(place: vec2<i32>, size: vec2<i32>) -> vec2<i32> {
    let twice = size * 2;
    // Some GPUs have no right remainder of a negative number. A blur reaches 96 pixels at most,
    // and `twice` is at least 2.
    let within = (place + twice * 48) % twice;
    return min(within, twice - 1 - within);
}

fn blurred(at: vec2<f32>, along: vec2<i32>) -> vec4<f32> {
    let size = vec2<i32>(textureDimensions(source));
    let reach = i32(ceil(pane.deviation * 3.0));
    var sum = vec3<f32>(0.0);
    var weights = 0.0;
    for (var step = -reach; step <= reach; step++) {
        let distance = f32(step) / pane.deviation;
        let weight = exp(-0.5 * distance * distance);
        let texel = mirrored(vec2<i32>(at) + along * step, size);
        sum += textureLoad(source, texel, 0).rgb * weight;
        weights += weight;
    }
    return vec4<f32>(sum / weights, 1.0);
}

@fragment
fn fs_across(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    return blurred(at.xy, vec2<i32>(1, 0));
}

@fragment
fn fs_down(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    return blurred(at.xy, vec2<i32>(0, 1));
}

// How much of the pixel at `at` is inside the popup's corners.
fn coverage(at: vec2<f32>) -> f32 {
    let half_size = (pane.area.zw - pane.area.xy) * 0.5;
    let from_middle = at - pane.area.xy - half_size;
    let top = select(pane.corners.x, pane.corners.y, from_middle.x > 0.0);
    let bottom = select(pane.corners.w, pane.corners.z, from_middle.x > 0.0);
    let radius = min(select(top, bottom, from_middle.y > 0.0), min(half_size.x, half_size.y));
    let past = abs(from_middle) - half_size + radius;
    let outside = length(max(past, vec2<f32>(0.0))) + min(max(past.x, past.y), 0.0) - radius;
    return clamp(0.5 - outside, 0.0, 1.0);
}

fn glass(at: vec2<f32>) -> vec3<f32> {
    let size = vec2<f32>(textureDimensions(source));
    let uv = (at - origin()) / pane.reduced / size;
    let color = textureSampleLevel(source, smoothly, uv, 0.0).rgb * pane.brightness;
    return min(color, vec3<f32>(1.0));
}

// A target whose format stores colours as they are (iced with `web-colors`, the client's build).
@fragment
fn fs_show(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    return vec4<f32>(glass(at.xy), coverage(at.xy));
}

// An sRGB target encodes on write, so the shader hands it linear values.
@fragment
fn fs_show_srgb(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let c = glass(at.xy);
    let linear = select(
        pow((c + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4)),
        c / 12.92,
        c <= vec3<f32>(0.04045),
    );
    return vec4<f32>(linear, coverage(at.xy));
}
