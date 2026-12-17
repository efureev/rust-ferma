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
// Underlines of a shape (FR-VT-3), in a pipeline of their own: a branch for them in `fs` made
// every frame of plain text 15% dearer on the GPU. The mode holds the shape, the thickness and
// the period in 1/64 px (Renderer::underline_cells); `uv` is in pixels from the top left of the
// run. How much of a pixel `d` from the middle of a line `t` thick the line covers:
static float covered(float d, float t) {
    return saturate(t * 0.5 - d + 0.5);
}
fragment float4 fs_line(VOut in [[stage_in]]) {
    float2 p = in.uv;
    float t = float((in.mode >> 8) & 0xff);
    float period = float(in.mode >> 16) / 64.0;
    float a = in.color.a;
    switch (in.mode & 0xff) {
        case 0: // double: a gap as thick as the lines
            a *= p.y < t || p.y >= 2.0 * t ? 1.0 : 0.0;
            break;
        case 1: { // a wave, a cell long: two parabolas, which the eye takes for a sine
            // The run is 3t high: the wave, t up and down, and its stroke fill it.
            float u = fract(p.x / period) * 2.0 - 1.0;
            float slope = t * 8.0 * (1.0 - 2.0 * abs(u)) / period;
            float d = abs(p.y - 1.5 * t - t * 4.0 * u * (1.0 - abs(u))) * rsqrt(1.0 + slope * slope);
            a *= covered(d, t);
            break;
        }
        case 2: { // dots: whole pixels, or they run into a grey line at 1x
            float from = round(floor(p.x / period) * period);
            a *= p.x >= from && p.x < from + t ? 1.0 : 0.0;
            break;
        }
        default: { // dashes three fifths of a cell long, the gap shared by their ends
            float on = round(period * 0.6);
            float at = fmod(p.x, period) - floor((period - on) * 0.5);
            a *= at >= 0.0 && at < on ? 1.0 : 0.0;
        }
    }
    return float4(in.color.rgb * a, a);
}
