#version 410 core
// The bloom's source in a frame that drew camo: the lit scene less the light
// the camo pass let through from what it hides. The preview's backdrop is not
// in the scene anywhere else, so it blooms nowhere.
uniform sampler2D scene;
uniform sampler2D camo;
out vec4 color;
void main() {
    ivec2 at = ivec2(gl_FragCoord.xy);
    color = max(texelFetch(scene, at, 0) - texelFetch(camo, at, 0), vec4(0.0));
}
