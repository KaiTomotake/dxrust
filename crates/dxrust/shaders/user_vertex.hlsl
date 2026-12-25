// 利用者が頂点シェーダーを設定していないときと、2Dの頂点を描くときに使う、頂点シェーダー。
// `DRAW_3D`を定義すると、3Dの頂点を受け取る。`SPECULAR`を定義すると、鏡面反射光の色と補助のテクスチャの座標を持つ、
// 2Dの頂点を受け取る。どちらも定義しなければ、それらを持たない2Dの頂点を受け取る。
// 出力の種類と順序は、原典の既定の頂点シェーダー(`VS3D_Normal`、`VS_Shader2D`、`VS2D_Normal`)と同じにする。
// 原典向けにコンパイルしたピクセルシェーダーは、この順序でなければ値を受け取れない。

// ライブラリの定数。並びは、`shader_constants.rs`の頂点シェーダーのb1とb2と同じ。行列は、行ごとの内積で変換する。
cbuffer Base : register(b1)
{
    float4 AntiViewportMatrix[4];
    float4 ProjectionMatrix[4];
    // 何も変えない行列なので、使わない。
    float4 ViewMatrix[3];
    // 頂点の座標を、ビュー座標にする行列。
    float4 LocalWorldMatrix[3];
};

cbuffer OtherMatrix : register(b2)
{
    float4 ShadowMapLightViewProjectionMatrix[12];
    float4 TextureMatrix[2];
};

struct Vertex
{
#ifdef DRAW_3D
    float3 position : POSITION0;
#else
    // 画面の座標、Z値、視点からの奥行き。
    float4 position : POSITION0;
#endif
    float4 diffuse : COLOR0;
#ifdef SPECULAR
    float4 specular : COLOR1;
#endif
    float2 uv : TEXCOORD0;
#if defined(DRAW_3D) || defined(SPECULAR)
    float2 sub_uv : TEXCOORD1;
#endif
};

struct Pixel
{
    float4 position : SV_Position;
    float4 diffuse : COLOR0;
#ifdef SPECULAR
    float4 specular : COLOR1;
#endif
    float2 uv : TEXCOORD0;
    float2 sub_uv : TEXCOORD1;
};

float4 to_clip(float4 position)
{
    return float4(
        dot(position, ProjectionMatrix[0]),
        dot(position, ProjectionMatrix[1]),
        dot(position, ProjectionMatrix[2]),
        dot(position, ProjectionMatrix[3]));
}

#ifdef DRAW_3D
float2 transform_uv(float2 uv)
{
    float4 position = float4(uv, 1.0f, 1.0f);
    return float2(dot(position, TextureMatrix[0]), dot(position, TextureMatrix[1]));
}
#endif

Pixel vs_main(Vertex input)
{
    Pixel output;
    output.diffuse = input.diffuse;
#ifdef DRAW_3D
    float4 local = float4(input.position, 1.0f);
    output.position = to_clip(float4(
        dot(local, LocalWorldMatrix[0]),
        dot(local, LocalWorldMatrix[1]),
        dot(local, LocalWorldMatrix[2]),
        1.0f));
    output.uv = transform_uv(input.uv);
    output.sub_uv = transform_uv(input.sub_uv);
#else
    // Wで割った結果が、変換した画面の座標と、頂点のZ値になる。
    float w = input.position.w;
    output.position = to_clip(float4(input.position.xy * w, 0.0f, w));
    output.position.z = input.position.z * output.position.w;
    output.uv = input.uv;
#ifdef SPECULAR
    output.specular = input.specular;
    output.sub_uv = input.sub_uv;
#else
    output.sub_uv = float2(0.0f, 0.0f);
#endif
#endif
    return output;
}
