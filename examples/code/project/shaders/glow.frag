#version 450
// A soft glow around a circle, for the particle sprites.

layout(location = 0) in vec2 uv;
layout(location = 0) out vec4 color;

layout(set = 0, binding = 0) uniform Params {
    vec4 tint;
    float radius;
    float softness;
} params;

float glow(vec2 p, float r, float soft) {
    float d = length(p) - r;
    return clamp(1.0 - d / soft, 0.0, 1.0);
}

void main() {
    vec2 p = uv * 2.0 - 1.0;
    float a = glow(p, params.radius, params.softness);
    color = vec4(params.tint.rgb * a, a * params.tint.a);
}
