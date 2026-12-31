#version 300 es
precision highp float;
in vec3 v_normal;
uniform vec4 u_color;
out vec4 o_color;
void main() {
    float d = max(dot(normalize(v_normal), vec3(0.37, 0.56, 0.74)), 0.0);
    o_color = vec4(u_color.rgb * (0.25 + 0.75 * d), 1.0);
}
