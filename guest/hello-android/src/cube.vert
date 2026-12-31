#version 300 es
in vec3 a_pos;
in vec3 a_normal;
uniform vec4 u_view; // seconds, width / height, tilt by the stick
out vec3 v_normal;
void main() {
    float a = u_view.x + u_view.z, b = 0.5 + u_view.w;
    mat3 ry = mat3(cos(a), 0.0, -sin(a), 0.0, 1.0, 0.0, sin(a), 0.0, cos(a));
    mat3 rx = mat3(1.0, 0.0, 0.0, 0.0, cos(b), sin(b), 0.0, -sin(b), cos(b));
    vec3 p = rx * ry * a_pos - vec3(0.0, 0.0, 5.0);
    v_normal = rx * ry * a_normal;
    gl_Position = vec4(1.8 * p.x / u_view.y, 1.8 * p.y, -1.02 * p.z - 0.2, -p.z);
}
