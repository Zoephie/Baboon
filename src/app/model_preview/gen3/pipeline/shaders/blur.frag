#version 410 core
uniform sampler2D picture;
uniform vec2 spread;
uniform float cover;
// Whether the blur works on the encoded picture rather than on light
// (`Gen3BlurSpace::Encoded`): each sample is encoded back to the byte the
// picture holds, and the result is written as it is, unencoded.
uniform bool encoded;
out vec4 color;
// The sRGB curve an `SRGB8_ALPHA8` texel was decoded by, undone.
vec3 encode(vec3 light) {
    vec3 low = light * 12.92;
    vec3 high = 1.055 * pow(light, vec3(1.0 / 2.4)) - 0.055;
    return mix(high, low, vec3(lessThanEqual(light, vec3(0.0031308))));
}
void main() {
    vec2 pixel = 1.0 / vec2(textureSize(picture, 0));
    vec2 place = gl_FragCoord.xy * pixel;
    vec3 sum = vec3(0.0);
    float total = 0.0;
    for (int y = -8; y <= 8; y++) {
        for (int x = -8; x <= 8; x++) {
            vec2 at = vec2(x, y) / 4.0;
            float weight = exp(-0.5 * dot(at, at));
            vec3 texel = texture(picture, place + at * spread * pixel * 8.0).rgb;
            sum += (encoded ? encode(texel) : texel) * weight;
            total += weight;
        }
    }
    color = vec4(sum / total, cover);
}
