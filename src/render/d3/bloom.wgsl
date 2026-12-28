struct Settings { threshold: f32, strength: f32, levels: f32, unused: f32 };

@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var smooth_sampler: sampler;
@group(0) @binding(2) var<uniform> settings: Settings;

struct Corner {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn corner(@builtin(vertex_index) index: u32) -> Corner {
    let p = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return Corner(vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0), vec2<f32>(p.x, 1.0 - p.y));
}

fn texel() -> vec2<f32> {
    return 1.0 / vec2<f32>(textureDimensions(source));
}

fn read(uv: vec2<f32>) -> vec3<f32> {
    return textureSampleLevel(source, smooth_sampler, uv, 0.0).rgb;
}

fn bright(uv: vec2<f32>) -> vec4<f32> {
    let c = min(read(uv), vec3<f32>(64.0));
    let most = max(max(c.r, c.g), c.b);
    let kept = c * max(most - settings.threshold, 0.0) / max(most, 0.0001);
    let weight = 1.0 / (1.0 + most);
    return vec4<f32>(kept * weight, weight);
}

@fragment
fn pick(in: Corner) -> @location(0) vec4<f32> {
    let t = texel();
    let sum = bright(in.uv + t * vec2<f32>(-1.0, -1.0)) + bright(in.uv + t * vec2<f32>(1.0, -1.0))
        + bright(in.uv + t * vec2<f32>(-1.0, 1.0)) + bright(in.uv + t * vec2<f32>(1.0, 1.0));
    return vec4<f32>(sum.rgb / sum.a, 1.0);
}

@fragment
fn shrink(in: Corner) -> @location(0) vec4<f32> {
    let t = texel();
    let around = read(in.uv + t * vec2<f32>(-1.0, -1.0)) + read(in.uv + t * vec2<f32>(1.0, -1.0))
        + read(in.uv + t * vec2<f32>(-1.0, 1.0)) + read(in.uv + t * vec2<f32>(1.0, 1.0));
    return vec4<f32>((read(in.uv) * 4.0 + around) / 8.0, 1.0);
}

fn spread(uv: vec2<f32>) -> vec3<f32> {
    let t = texel();
    let sides = read(uv + t * vec2<f32>(-1.0, 0.0)) + read(uv + t * vec2<f32>(1.0, 0.0))
        + read(uv + t * vec2<f32>(0.0, -1.0)) + read(uv + t * vec2<f32>(0.0, 1.0));
    let corners = read(uv + t * vec2<f32>(-0.5, -0.5)) + read(uv + t * vec2<f32>(0.5, -0.5))
        + read(uv + t * vec2<f32>(-0.5, 0.5)) + read(uv + t * vec2<f32>(0.5, 0.5));
    return (sides + corners * 2.0) / 12.0;
}

@fragment
fn grow(in: Corner) -> @location(0) vec4<f32> {
    return vec4<f32>(spread(in.uv), 0.0);
}

@fragment
fn lay(in: Corner) -> @location(0) vec4<f32> {
    return vec4<f32>(spread(in.uv) * settings.strength / settings.levels, 0.0);
}
