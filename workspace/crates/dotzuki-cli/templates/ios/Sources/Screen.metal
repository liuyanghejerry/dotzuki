#include <metal_stdlib>
using namespace metal;

struct PixelVertex {
    float4 position [[position]];
    float2 uv;
};

vertex PixelVertex fullscreen(uint id [[vertex_id]]) {
    const float2 uv = float2((id << 1) & 2, id & 2);
    return { float4(uv * float2(2, -2) + float2(-1, 1), 0, 1), uv };
}

fragment float4 pixelColor(PixelVertex in [[stage_in]], texture2d<float> pixels [[texture(0)]]) {
    constexpr sampler nearestPixel(filter::nearest, address::clamp_to_edge);
    return pixels.sample(nearestPixel, in.uv);
}
