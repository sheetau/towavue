
Texture2D source_texture : register(t0);
SamplerState source_sampler : register(s0);
cbuffer Transform : register(b0) {
    float4 origin;
    float4 x_axis;
    float4 y_axis;
};

// Each tap combines the overlap of two adjacent texels using the linear
// sampler. Bound work for extreme zoom-out (even a one-pixel viewport).
float2 area_tap(float start, float end, float first, int index) {
    if (end - start > 63.0) {
        return float2(lerp(start, end, (index + 0.5) / 32.0), 1.0 / 32.0);
    }
    float base = first + index * 2;
    float weight = min(end, base + 2.0) - max(start, base);
    float second = saturate(end - base - 1.0);
    return float2(base + 0.5 + second / max(weight, 1e-7), weight / (end - start));
}

float4 main(float4 position : SV_POSITION, float2 uv : TEXCOORD0) : SV_TARGET {
    uint width, height;
    source_texture.GetDimensions(width, height);
    float2 size = float2(width, height);
    float2 opposite = origin.xy + x_axis.xy + y_axis.xy;
    float2 low = min(origin.xy, opposite) * size + 0.5;
    float2 high = max(origin.xy, opposite) * size - 0.5;
    float2 sample_uv = origin.xy + uv.x * x_axis.xy + uv.y * y_axis.xy;
    // A one-texel footprint interpolates adjacent centers on magnified axes.
    float2 span = max(1.0, origin.zw * size);
    if (all(span == 1.0)) {
        float2 half_texel = 0.5 / size;
        return float4(source_texture.SampleLevel(source_sampler,
            clamp(sample_uv, min(origin.xy, opposite) + half_texel,
                max(origin.xy, opposite) - half_texel), 0).rgb, 1.0);
    }
    float2 start = sample_uv * size - span * 0.5;
    float2 end = start + span;
    float2 first = floor(start);
    int2 taps = int2(min(32.0, ceil((end - first) * 0.5)));
    float3 color = 0;
    [loop] for (int y = 0; y < taps.y; ++y) {
        float2 ty = area_tap(start.y, end.y, first.y, y);
        float3 row = 0;
        [loop] for (int x = 0; x < taps.x; ++x) {
            float2 tx = area_tap(start.x, end.x, first.x, x);
            row += source_texture.SampleLevel(source_sampler,
                clamp(float2(tx.x, ty.x), low, high) / size, 0).rgb * tx.y;
        }
        color += row * ty.y;
    }
    // Video is opaque on the composition surface, independently of source alpha.
    return float4(color, 1.0);
}
