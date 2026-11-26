// A 9-tap blur in one direction.
Texture2D<float4> source : register(t0);
SamplerState linearClamp : register(s0);

cbuffer Blur : register(b0) {
    float2 direction;
    float2 texel;
};

static const float weights[5] = { 0.227, 0.194, 0.121, 0.054, 0.016 };

float4 ps_main(float4 pos : SV_Position, float2 uv : TEXCOORD0) : SV_Target {
    float4 sum = source.Sample(linearClamp, uv) * weights[0];
    [unroll]
    for (int i = 1; i < 5; i++) {
        float2 offset = direction * texel * i;
        sum += source.Sample(linearClamp, uv + offset) * weights[i];
        sum += source.Sample(linearClamp, uv - offset) * weights[i];
    }
    return sum;
}
