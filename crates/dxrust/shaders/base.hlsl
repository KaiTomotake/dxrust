// 2D描画の基本のシェーダー。
// 原典の`Base_PS.hlsl`の`ps_normal`の種類を、定数で切り替える。計算の順序は原典と同じ。

cbuffer Constants : register(b0)
{
    // 画素の座標を、クリップ座標に変換する倍率。
    float2 PositionScale;
    // 0より大きければ、アルファが掛かった色として扱う。
    float PremulAlpha;
    float Reserved;
    // 足す色。
    float3 AddColor;
    // 色の倍率。
    float Multiplier;
    // アルファが、基準の値より小さい、等しい、大きいときに描くか。描くなら1、描かないなら0。
    float3 AlphaTest;
    // アルファテストの基準の値。
    float AlphaRef;
    // 0より大きければ、画像の色を白とみなす。
    float IgnoreGraphColor;
    // 0より大きければ、画像の色を反転する。
    float Inverse;
    // 0より大きければ、画像のアルファを使わない。
    float IgnoreGraphAlpha;
    // 0より大きければ、アルファが小さいほど白に近付ける。
    float MulBlend;
    // 頂点の座標を変換する行列。1行目にX座標、2行目にY座標を掛け、3行目を足す。結果は、画素の座標にWを掛けたX、Yと、W。
    float3 TransformX;
    float3 TransformY;
    float3 TransformOrigin;
};

// 等しいとみなすアルファの差。形式の変換の誤差より大きく、8ビットの値の積の最小の差(1/65025)より小さい。
static const float ALPHA_EPSILON = 0.000001f;

Texture2D Graph : register(t0);
SamplerState GraphSampler : register(s0);

struct Vertex
{
    float2 position : POSITION;
    float2 uv : TEXCOORD0;
    float4 diffuse : COLOR0;
};

struct Pixel
{
    float4 position : SV_Position;
    float2 uv : TEXCOORD0;
    float4 diffuse : COLOR0;
};

Pixel vs_main(Vertex input)
{
    Pixel output;
    float3 position = input.position.x * TransformX + input.position.y * TransformY + TransformOrigin;
    output.position = float4(position.xy * PositionScale + float2(-1.0f, 1.0f) * position.z, 0.0f, position.z);
    output.uv = input.uv;
    output.diffuse = input.diffuse;
    return output;
}

float4 ps_main(Pixel input) : SV_Target
{
    float4 graph = Graph.Sample(GraphSampler, input.uv);
    graph.rgb = IgnoreGraphColor > 0.0f ? float3(1.0f, 1.0f, 1.0f) : graph.rgb;
    graph.rgb = Inverse > 0.0f ? 1.0f - graph.rgb : graph.rgb;

    float4 color = graph * input.diffuse;
    color.a = IgnoreGraphAlpha > 0.0f ? input.diffuse.a : color.a;
    color.rgb *= Multiplier;
    color = MulBlend > 0.0f ? lerp(1.0f, color, color.a) : color;

    float difference = color.a - AlphaRef;
    float drawn = difference < -ALPHA_EPSILON ? AlphaTest.x
        : difference > ALPHA_EPSILON ? AlphaTest.z
        : AlphaTest.y;
    clip(drawn - 0.5f);

    color.rgb += PremulAlpha > 0.0f ? AddColor * graph.a : AddColor;
    color.rgb *= PremulAlpha > 0.0f ? input.diffuse.a : 1.0f;
    return color;
}
