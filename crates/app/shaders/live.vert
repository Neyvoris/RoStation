#version 300 es
in vec3 a_pos;
in vec3 a_normal;
in vec2 a_uv;
uniform mat4 u_viewProj;
uniform vec4 u_place[8];
uniform float u_time;
out vec3 v_normal;
out vec2 v_uv;
out float v_wave;
void main() {
    vec4 p = u_place[gl_VertexID / 36];
    v_wave = 0.0;
    for (int i = 1; i <= 3; i++) v_wave += sin(u_time * float(i) + p.x * 0.3 + p.z * 0.2) / float(i);
    v_normal = a_normal;
    v_uv = a_uv;
    gl_Position = u_viewProj * vec4(a_pos * p.w + p.xyz + vec3(0.0, v_wave, 0.0), 1.0);
}
