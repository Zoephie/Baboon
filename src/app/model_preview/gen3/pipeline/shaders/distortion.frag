#version 410 core
// `displacement.hlsl`'s `default_ps` (`c_rasterizer::draw_full_window_displacement`,
// H3 MCC 0x18069B670): the distortion target less its rest value, clipped
// where that is zero, then the scene copy read where the pixel leans, both
// samplers bilinear and clamped. The filtering is done here, four texel
// fetches and a lerp, so the copy's own sampler state does not matter and the
// weights are full precision, as the wgpu apply's (`next/effects/distortion.rs`).
uniform sampler2D scene;
uniform sampler2D displacement;
out vec4 color;

// `setup_targets_distortion`'s clear `0x00808000` as the `RG16F` target holds
// it (`GL_DISTORTION_REST`).
const float REST = 257.0 / 512.0;

// A bilinear, clamped read of `map` at `uv` (0..1 across it).
vec4 bilinear(sampler2D map, vec2 uv) {
    ivec2 size = textureSize(map, 0);
    ivec2 last = size - ivec2(1);
    vec2 p = uv * vec2(size) - vec2(0.5);
    vec2 base = floor(p);
    vec2 f = p - base;
    ivec2 i = ivec2(base);
    vec4 a = texelFetch(map, clamp(i, ivec2(0), last), 0);
    vec4 b = texelFetch(map, clamp(i + ivec2(1, 0), ivec2(0), last), 0);
    vec4 c = texelFetch(map, clamp(i + ivec2(0, 1), ivec2(0), last), 0);
    vec4 d = texelFetch(map, clamp(i + ivec2(1, 1), ivec2(0), last), 0);
    return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}

void main() {
    // The target is the frame's size, so its bilinear read at a pixel's
    // centre is that pixel's texel.
    vec2 lean = texelFetch(displacement, ivec2(gl_FragCoord.xy), 0).xy - vec2(REST);
    if (dot(lean, lean) <= 0.0) {
        discard;
    }
    vec2 place = gl_FragCoord.xy / vec2(textureSize(scene, 0));
    // The game's v runs down the frame, these rows up.
    color = bilinear(scene, place + vec2(lean.x, -lean.y));
}
