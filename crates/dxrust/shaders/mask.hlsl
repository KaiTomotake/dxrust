// マスクを使って、描いた結果を描画先に書き込むシェーダー。頂点シェーダーは`base.hlsl`のものを使う。
// マスク画面を使うときは`MASK_SCREEN`、画像を使うときは`MASK_GRAPH`を定義してコンパイルする。

// 描いた結果。
Texture2D Graph : register(t0);
SamplerState GraphSampler : register(s0);
Texture2D Mask : register(t1);
// 描く前の描画先。
Texture2D Before : register(t2);

cbuffer Constants : register(b0)
{
    // マスクのうち、値として使う成分だけが1。
    float4 Channel;
    // マスクから読む範囲の、左上と右下の画素の中心。
    float4 MaskRange;
    // 描画先の大きさ。
    float2 TargetSize;
    // マスクの画素の座標に掛けて、画像の座標にする値。
    float2 MaskScale;
    // マスクから読む範囲の左上。
    float2 MaskOrigin;
    // 効果を反転するなら1。
    float Reverse;
};

struct Pixel
{
    float4 position : SV_Position;
    float2 uv : TEXCOORD0;
};

float4 ps_main(Pixel input) : SV_Target
{
    float4 color = Graph.Sample(GraphSampler, input.uv);
    float4 before = Before.Sample(GraphSampler, input.uv);
    // 描かなかった画素には、書き込まない。
    clip(any(color != before) ? 1.0f : -1.0f);

    float2 position = clamp(input.uv * TargetSize + MaskOrigin, MaskRange.xy, MaskRange.zw);
    float value = dot(Mask.Sample(GraphSampler, position * MaskScale), Channel);
    // 描いた結果を書き込む割合。
    float ratio = Reverse > 0.5f ? value : 1.0f - value;
#ifdef MASK_SCREEN
    // マスクの値が、端の値(255段階の0か255)のときだけ書き込む。
    clip(ratio - 0.999f);
    return color;
#endif
#ifdef MASK_GRAPH
    clip(ratio > 0.0f ? 1.0f : -1.0f);
    return ratio >= 1.0f ? color : lerp(before, color, ratio);
#endif
}
