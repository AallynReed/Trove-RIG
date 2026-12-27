struct Globals {
    camera: mat4x4<f32>,
    // Towards the light, which follows the camera.
    light: vec4<f32>,
    size: vec2<f32>,
    radius: f32,
    linear: f32,
}

@group(0) @binding(0) var<uniform> globals: Globals;

struct Out {
    @builtin(position) position: vec4<f32>,
    @location(0) color: vec4<f32>,
    @location(1) normal: vec3<f32>,
}

@vertex
fn solid(@location(0) place: vec3<f32>, @location(1) normal: vec3<f32>, @location(2) color: vec4<f32>) -> Out {
    return Out(globals.camera * vec4(place, 1.0), color, normal);
}

@fragment
fn paint(in: Out, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let size = length(in.normal);
    if size < 1e-12 {
        return vec4(in.color.rgb * in.color.a, in.color.a);
    }
    let shade = dot(in.normal / size, globals.light.xyz);
    let lit = 0.42 + 0.58 * clamp(shade * 0.5 + 0.5, 0.0, 1.0);
    return vec4(in.color.rgb * lit * in.color.a, in.color.a);
}

struct Whole {
    @builtin(position) position: vec4<f32>,
    @location(0) at: vec2<f32>,
}

@group(1) @binding(0) var picture: texture_2d<f32>;
@group(1) @binding(1) var smooth_sampler: sampler;

@vertex
fn whole(@builtin(vertex_index) index: u32) -> Whole {
    let at = vec2(f32((index << 1u) & 2u), f32(index & 2u));
    return Whole(vec4(at * vec2(2.0, -2.0) + vec2(-1.0, 1.0), 0.0, 1.0), at);
}

@fragment
fn show(in: Whole) -> @location(0) vec4<f32> {
    var color = textureSample(picture, smooth_sampler, in.at).rgb;
    if globals.linear > 0.5 {
        color = select(pow((color + 0.055) / 1.055, vec3(2.4)), color / 12.92, color <= vec3(0.04045));
    }
    // Only the lower corners are round: the toolbar is above.
    let half_size = globals.size * 0.5;
    let from_middle = abs(in.at * globals.size - half_size);
    let corner = from_middle - half_size + globals.radius;
    let outside = length(max(corner, vec2(0.0))) - globals.radius;
    let lower = in.at.y > 0.5;
    let alpha = select(1.0, clamp(0.5 - outside, 0.0, 1.0), lower);
    return vec4(color * alpha, alpha);
}
