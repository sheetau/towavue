void vs_egui(
    in const float2 i_pos  : POSITION,
    in const float2 i_uv   : TEXCOORD,
    in const float4 i_color: COLOR,
    out      float4 o_pos  : SV_POSITION,
    out      float2 o_uv   : TEXCOORD,
    out      float4 o_color: COLOR) {
    o_pos   = float4(i_pos, 0.0, 1.0);
    o_uv    = i_uv;
    o_color = i_color;
}

Texture2D<float4> g_texture: register(t0);
SamplerState      g_sampler: register(s0);

float4 ps_egui(
    in const float4 i_pos  : SV_POSITION,
    in const float2 i_uv   : TEXCOORD,
    in const float4 i_color: COLOR): SV_TARGET {
    return i_color * g_texture.Sample(g_sampler, i_uv);
}

// Explicit LOD avoids hardware-dependent implicit-LOD changes when UI
// meshes switch between base-only and mipmapped samplers on the same shader.
float4 sample_media(float2 i_uv) {
    uint width, height;
    g_texture.GetDimensions(width, height);
    float2 dx = ddx(i_uv) * float2(width, height);
    float2 dy = ddy(i_uv) * float2(width, height);
    float footprint = max(dot(dx, dx), dot(dy, dy));
    if (footprint <= 1.0) {
        // Preserve the selected nearest/linear magnification exactly.
        return g_texture.Sample(g_sampler, i_uv);
    }
    float lod = 0.5 * log2(footprint);
    // Reduce trilinear softness by half a level, without falling back to raw
    // pixels once the footprint reaches two texels. No extra texture taps.
    lod = max(min(lod, 1.0), lod - 0.5);
    return g_texture.SampleLevel(g_sampler, i_uv, lod);
}

float4 ps_egui_minification(float4 pos : SV_POSITION, float2 uv : TEXCOORD, float4 color : COLOR) : SV_TARGET {
    return color * sample_media(uv);
}

// The lookup texture stores the curve in R and saturation percent in G.
// Sample the resident media at its display footprint before adjusting straight RGB.
Texture2D<float4> g_curve : register(t1);
float4 ps_color_preview(float4 pos : SV_POSITION, float2 uv : TEXCOORD, float4 color : COLOR) : SV_TARGET {
    float4 pixel = sample_media(uv);
    if (g_curve.Load(int3(0, 0, 0)).b > 0.0) return color * pixel;
    uint3 index = uint3(round(saturate(pixel.rgb / max(pixel.a, 1.0 / 255.0)) * 255.0));
    float2 red = g_curve.Load(int3(index.r, 0, 0)).rg;
    float3 rgb = float3(red.r, g_curve.Load(int3(index.g, 0, 0)).r, g_curve.Load(int3(index.b, 0, 0)).r);
    float gray = dot(rgb, float3(0.2126, 0.7152, 0.0722));
    rgb = saturate(lerp(gray.xxx, rgb, red.g * 2.55));
    return color * float4(rgb * pixel.a, pixel.a);
}
