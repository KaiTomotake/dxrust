// 描画画面を、拡大してスワップチェインへ転送する。
// 転送先の矩形はビューポートで指定し、頂点はその全体を覆う。

Texture2D Screen : register(t0);
SamplerState ScreenSampler : register(s0);

struct Vertex
{
    float2 position : POSITION;
    float2 uv : TEXCOORD0;
    float4 bounds : TEXCOORD1;
};

struct Pixel
{
    float4 position : SV_Position;
    float2 uv : TEXCOORD0;
    // 表示する範囲の、端の画素の中心。全ての頂点で同じ値にする。
    // `nointerpolation`は機能レベル9では使えない。補間しても、誤差はサンプラーの精度より小さい。
    float4 bounds : TEXCOORD1;
};

Pixel vs_main(Vertex input)
{
    Pixel output;
    output.position = float4(input.position, 0.0f, 1.0f);
    output.uv = input.uv;
    output.bounds = input.bounds;
    return output;
}

float4 ps_main(Pixel input) : SV_Target
{
    return Screen.Sample(ScreenSampler, clamp(input.uv, input.bounds.xy, input.bounds.zw));
}
