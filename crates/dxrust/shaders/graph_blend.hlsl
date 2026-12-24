// 2つの画像を合成するシェーダー。頂点シェーダーは`base.hlsl`のものを使う。
// 合成の種類ごとに、`filter/graph_blend.rs`の`define`の名前を定義してコンパイルする。
// `PREMUL_ALPHA`も定義すると、アルファが掛かった色を、アルファで割ってから合成し、最後に掛け直す。

Texture2D Graph : register(t0);
SamplerState GraphSampler : register(s0);
// ブレンド画像。
Texture2D BlendGraph : register(t1);
SamplerState BlendSampler : register(s1);

struct Pixel
{
    float4 position : SV_Position;
    float2 uv : TEXCOORD0;
};

// 並びは、`filter/graph_blend.rs`と同じにする。
cbuffer Constants : register(b0)
{
    // `Graph`の座標を、`BlendGraph`の座標に直す倍率と、足す値。
    float4 BlendTransform;
    // 読む位置を収める、左上と右下の座標。
    float4 BlendRange;
    // 最も近い画素を選んで拡大する軸では、`BlendGraph`の大きさと、1画素の大きさ。ほかの軸では0。
    float4 BlendTexel;
#ifdef RGBA_SELECT_MIX
    // 出力の成分ごとの、`Graph`と`BlendGraph`の成分に掛ける値と、最後に足す値。
    float4 GraphWeights[4];
    float4 BlendWeights[4];
    float4 Offset;
#else
    // ブレンド効果の影響度。
    float4 Ratio;
#endif
};

// これより小さいアルファでは、色を黒とみなす。
static const float MIN_ALPHA = 0.001f;

float4 divide_alpha(float4 color)
{
    color.rgb = color.a < MIN_ALPHA ? 0.0f : color.rgb / color.a;
    return color;
}

// `color`が0.5より小さければ乗算、それ以外ではスクリーンの、2倍の強さの合成。`base`がどちらかを決める。
float3 overlay(float3 base, float3 color, float3 blend)
{
    float3 product = color * blend;
    return base < 0.5f ? 2.0f * product : 2.0f * (color + blend - product) - 1.0f;
}

#ifdef RGBA_SELECT_MIX
float4 mix(float4 color, float4 blend)
{
    float4 result;
    result.r = dot(color, GraphWeights[0]) + dot(blend, BlendWeights[0]);
    result.g = dot(color, GraphWeights[1]) + dot(blend, BlendWeights[1]);
    result.b = dot(color, GraphWeights[2]) + dot(blend, BlendWeights[2]);
    result.a = dot(color, GraphWeights[3]) + dot(blend, BlendWeights[3]);
    return result + Offset;
}
#elif defined(NORMAL_ALPHA_CH) || defined(ADD_ALPHA_CH)
float4 mix(float4 color, float4 blend)
{
    float blend_alpha = blend.a * Ratio.x;
    float rest = 1.0f - blend_alpha;
    float alpha = rest * color.a + blend_alpha;
#ifdef NORMAL_ALPHA_CH
    float3 total = rest * color.a * color.rgb + blend_alpha * blend.rgb;
#else
    float3 total = color.a * color.rgb + blend_alpha * blend.rgb;
#endif
    // 0で割らず、色を黒にする。
    float4 result = float4(alpha != 0.0f ? total / alpha : 0.0f, alpha);
#ifdef ADD_ALPHA_CH
    result = saturate(result);
#endif
    return result;
}
#elif defined(MULTIPLE_A_ONLY)
float4 mix(float4 color, float4 blend)
{
    color.a = lerp(color.a, color.a * blend.a, Ratio.x);
    return color;
}
#else
float4 mix(float4 color, float4 blend)
{
    float3 c = color.rgb;
    float3 b = blend.rgb;
#if defined(NORMAL)
    float3 mixed = b;
#elif defined(MULTIPLE)
    float3 mixed = c * b;
#elif defined(DIFFERENCE)
    float3 mixed = saturate(c - b);
#elif defined(ADD)
    float3 mixed = saturate(c + b);
#elif defined(SCREEN)
    float3 mixed = 1.0f - (1.0f - c) * (1.0f - b);
#elif defined(OVERLAY)
    float3 mixed = saturate(overlay(c, c, b));
#elif defined(DODGE)
    float3 mixed = saturate(b <= 0.999f ? c / (1.0f - b) : 1.0f);
#elif defined(BURN)
    float3 mixed = saturate(b > 0.0001f ? 1.0f - (1.0f - c) / b : 0.0f);
#elif defined(DARKEN)
    float3 mixed = min(c, b);
#elif defined(LIGHTEN)
    float3 mixed = max(c, b);
#elif defined(SOFT_LIGHT)
    float3 mixed = pow(max(c, 0.0f), b < 0.5f ? 2.0f * (1.0f - b) : 0.5f / b);
#elif defined(HARD_LIGHT)
    float3 mixed = saturate(overlay(b, c, b));
#elif defined(EXCLUSION)
    float3 mixed = c + b - 2.0f * c * b;
#endif
#if defined(OVERLAY) || defined(DODGE) || defined(BURN) || defined(HARD_LIGHT)
    // 原典に合わせ、これらの種類では、小数の画像のアルファも0から1の範囲に収める。
    blend.a = saturate(blend.a);
#endif
    color.rgb = lerp(c, mixed, Ratio.x * blend.a);
    return color;
}
#endif

float4 ps_main(Pixel input) : SV_Target
{
    float4 color = Graph.Sample(GraphSampler, input.uv);
    float2 position = input.uv * BlendTransform.xy + BlendTransform.zw;
    // 画素の中心に揃える。サンプラーの位置の精度では、大きく拡大したときに隣の画素を選ぶことがある。
    // 縮小する軸で揃えると、隣の画素との差が場所によって変わり、大きさの違うミップマップが混ざる。
    position += (0.5f - frac(position * BlendTexel.xy)) * BlendTexel.zw;
    float4 blend = BlendGraph.Sample(BlendSampler, clamp(position, BlendRange.xy, BlendRange.zw));
#ifdef PREMUL_ALPHA
    color = divide_alpha(color);
    blend = divide_alpha(blend);
#endif
    color = mix(color, blend);
#ifdef PREMUL_ALPHA
    color.rgb *= color.a;
#endif
    return color;
}
