#include <metal_stdlib>
using namespace metal;
struct Inst { float4 rect; ushort4 uv; uchar4 color; uint mode; };
struct VOut { float4 pos [[position]]; float2 uv; float4 color; uint mode [[flat]]; };
vertex VOut vs(uint vid [[vertex_id]], uint iid [[instance_id]],
               const device Inst* inst [[buffer(0)]], constant float2& viewport [[buffer(1)]]) {
    Inst i = inst[iid];
    float2 corner = float2(float(vid & 1), float(vid >> 1));
    float2 px = i.rect.xy + corner * i.rect.zw;
    VOut o;
    o.pos = float4(px.x / viewport.x * 2.0 - 1.0, 1.0 - px.y / viewport.y * 2.0, 0.0, 1.0);
    o.uv = float2(i.uv.xy) + corner * float2(i.uv.zw);
    o.color = float4(i.color) / 255.0;
    o.mode = i.mode;
    return o;
}
fragment float4 fs(VOut in [[stage_in]], texture2d<float> mask [[texture(0)]], texture2d<float> color [[texture(1)]]) {
    constexpr sampler s(coord::pixel, filter::nearest);
    if (in.mode == 1) {
        // Light text on a dark background gets sharper edges: coverage to the power 1/1.4
        // narrows the grey fringe that plain blending in sRGB leaves (Terminal and iTerm2 draw
        // with font smoothing, off for apps since macOS 10.14). Dark text keeps its coverage:
        // there the same curve made it heavy.
        float lum = dot(in.color.rgb, float3(0.2126, 0.7152, 0.0722));
        float k = mix(1.0, 1.0 / 1.4, smoothstep(0.35, 0.65, lum));
        float a = pow(mask.sample(s, in.uv).r, k) * in.color.a;
        return float4(in.color.rgb * a, a);
    }
    if (in.mode == 2) {
        return color.sample(s, in.uv);
    }
    return float4(in.color.rgb * in.color.a, in.color.a);
}
