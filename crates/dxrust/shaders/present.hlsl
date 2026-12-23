// 描画画面を、拡大してスワップチェインへ転送する。
// 転送先の矩形はビューポートで指定し、頂点はその全体を覆う。

Texture2D Screen : register(t0);
SamplerState ScreenSampler : register(s0);

struct Vertex
{
    float2 position : POSITION;
    float2 uv : TEXCOORD0;
};

struct Pixel
{
    float4 position : SV_Position;
    float2 uv : TEXCOORD0;
};

Pixel vs_main(Vertex input)
{
    Pixel output;
    output.position = float4(input.position, 0.0f, 1.0f);
    output.uv = input.uv;
    return output;
}

float4 ps_main(Pixel input) : SV_Target
{
    return Screen.Sample(ScreenSampler, input.uv);
}
