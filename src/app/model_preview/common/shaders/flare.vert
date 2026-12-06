#version 330
layout(location = 0) in vec4 a_clip;
layout(location = 1) in vec2 a_uv;
// Only the per-corner colour quads' vertex array streams it; the fragment
// stage reads it only while `u_vertex_color` is set.
layout(location = 2) in vec4 a_color;
out vec2 v_uv;
out vec4 v_color;
void main() {
    gl_Position = a_clip;
    v_uv = a_uv;
    v_color = a_color;
}
