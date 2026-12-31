uniform vec4 u_color;
varying vec3 v_normal;

void main()
{
	vec3 n = normalize(v_normal);
	float d = max(dot(n, vec3(0.40, 0.70, 0.59)), 0.0);
	gl_FragColor = vec4(u_color.xyz * (0.3 + 0.7 * d), 1.0);
}
