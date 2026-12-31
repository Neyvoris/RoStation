#version 300 es
precision highp float;
in vec3 v_normal;
in vec2 v_uv;
in float v_wave;
uniform vec3 u_light;
uniform sampler2D u_albedo;
uniform sampler2D u_detail;
out vec4 o_color;
void main() {
    vec4 a = texture(u_albedo, v_uv);
    if (a.a < 0.1) discard;
    float d = max(dot(normalize(v_normal), u_light), 0.0);
    vec3 warm = mix(vec3(0.2, 0.5, 1.0), vec3(1.0, 0.6, 0.2), 0.5 + 0.27 * v_wave);
    o_color = vec4(a.rgb * warm * texture(u_detail, v_uv * 4.0).rgb * (0.3 + 0.7 * d), 1.0);
}
