// シャドウマップから、影の濃さを求める計算。`lighting.hlsl`の前に置いてコンパイルする。
// 原典の`Base_3D_PixelLighting_PS.hlsl`などの、`SHADOWMAP`の部分に当たる。

#define SHADOW

// 同時に使うシャドウマップの数。`shadow_map.rs`の`SLOT_NUM`と同じ。
#define SHADOW_MAP_NUM 3

struct ShadowMap
{
    // ビュー座標を、シャドウマップの射影の座標に変換する行列。`(X座標, Y座標, Z座標, 1)`と掛けて足すと、それぞれの成分になる。
    float4 ToX;
    float4 ToY;
    float4 ToZ;
    // シャドウマップの値に足す深度。
    float AdjustDepth;
    // 影の濃さが変わり始めてから終わるまでの、深度の差の逆数。
    float Sharpness;
    // 使うなら1、使わないなら0。
    float Enabled;
    float ShadowMapReserved;
};

cbuffer Shadow : register(b2)
{
    ShadowMap ShadowMaps[SHADOW_MAP_NUM];
};

Texture2D ShadowMap0 : register(t2);
Texture2D ShadowMap1 : register(t3);
Texture2D ShadowMap2 : register(t4);
SamplerState ShadowSampler : register(s1);

// ビュー座標の`position`に、シャドウマップの光が届く割合を求める。シャドウマップの範囲の外には、必ず届く。
float shadow_rate(Texture2D map, ShadowMap shadow, float3 position)
{
    float4 view = float4(position, 1.0f);
    float3 projected = float3(dot(view, shadow.ToX), dot(view, shadow.ToY), dot(view, shadow.ToZ));
    bool is_inside = all(abs(projected.xy) <= 1.0f) && projected.z >= 0.0f && projected.z <= 1.0f;
    float2 uv = float2(projected.x * 0.5f + 0.5f, 0.5f - projected.y * 0.5f);
    float depth = map.SampleLevel(ShadowSampler, uv, 0.0f).r + shadow.AdjustDepth;
    float rate = saturate((depth - projected.z) * shadow.Sharpness + 1.0f);
    rate = rate * rate * (3.0f - 2.0f * rate);
    return shadow.Enabled > 0.0f && is_inside ? rate : 1.0f;
}

// 3つのシャドウマップの、光が届く割合。
float3 shadow_rates(float3 position)
{
    return float3(
        shadow_rate(ShadowMap0, ShadowMaps[0], position),
        shadow_rate(ShadowMap1, ShadowMaps[1], position),
        shadow_rate(ShadowMap2, ShadowMaps[2], position));
}
