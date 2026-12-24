// モデルの材質の、2枚目以降の画像を使う計算。`base.hlsl`の前に置き、`MATERIAL_MAPS`を定義してコンパイルする。
// ライトを使うなら、`lighting.hlsl`の後に置く。原典の`MV1Default_PixelLighting_PS.hlsl`などに当たる。
// 機能レベル10.0以上だけで使う。画像がない所には、白い画像を渡す。

// 画像を合成する方法の番号は、0が合成しない、1が半透明、2が加算、3が乗算、4が乗算の2倍。`model/material.rs`の`BlendCode`と同じ。
cbuffer MaterialMaps : register(b4)
{
    // 面の色の決め方。0が標準、1がトゥーン、2がMMD互換のトゥーン。
    float Shading;
    // 0より大きければ、法線マップを使う。
    float UseNormalMap;
    // 2枚目のディフューズマップを合成する方法。
    float SubBlend;
    // スフィアマップを合成する方法。
    float SphereBlend;
    // トゥーンの、拡散反射光と鏡面反射光のグラデーションを合成する方法。
    float DiffuseGradBlend;
    float SpecularGradBlend;
    // 0より大きければ、スペキュラマップがある。
    float HasSpecularMap;
    // 次の値は、画像がアルファを持たないなら1、持つなら0。
    float GraphOpaque;
    float SubOpaque;
    float DiffuseGradOpaque;
    float SpecularGradOpaque;
    float SphereOpaque;
    float SpecularOpaque;
    float3 MaterialMapsReserved;
};

Texture2D NormalMap : register(t5);
SamplerState NormalSampler : register(s2);
Texture2D SpecularMap : register(t6);
SamplerState SpecularSampler : register(s3);
Texture2D DiffuseGrad : register(t7);
SamplerState DiffuseGradSampler : register(s4);
Texture2D SpecularGrad : register(t8);
SamplerState SpecularGradSampler : register(s5);
Texture2D SphereMap : register(t9);
SamplerState SphereSampler : register(s6);
Texture2D SubGraph : register(t10);
SamplerState SubSampler : register(s7);

bool is_blend(float blend, float code)
{
    return abs(blend - code) < 0.5f;
}

// アルファを持たない画像のアルファは決まっていないので、1にする。
float4 opaque_if(float4 color, float is_opaque)
{
    return float4(color.rgb, is_opaque > 0.0f ? 1.0f : color.a);
}

// `premul`が0より大きければ、`color`は、アルファが掛かった色を表す。

// 重ねる色に掛ける、`color`に掛かっているアルファ。
float coverage_of(float4 color, float premul)
{
    return premul > 0.0f ? color.a : 1.0f;
}

// `base`の色に`top`を重ねる。アルファは変えない。
float4 blend_color(float4 base, float4 top, float blend, float premul)
{
    float3 color = top.rgb * coverage_of(base, premul);
    base.rgb = is_blend(blend, 1.0f) ? lerp(base.rgb, color, top.a)
        : is_blend(blend, 2.0f) ? base.rgb + color
        : is_blend(blend, 3.0f) ? base.rgb * top.rgb
        : is_blend(blend, 4.0f) ? base.rgb * top.rgb * 2.0f
        : base.rgb;
    return base;
}

// アルファに`rate`を掛ける。
float4 scale_alpha(float4 color, float rate, float premul)
{
    return color * float4(premul > 0.0f ? rate.xxx : 1.0f, rate);
}

// 1枚目のディフューズマップの色に、2枚目を重ねる。
float4 blend_sub_graph(float4 graph, float2 uv, float premul)
{
    graph = opaque_if(graph, GraphOpaque);
    float4 sub = opaque_if(SubGraph.Sample(SubSampler, uv), SubOpaque);
    float4 color = blend_color(graph, sub, SubBlend, premul);
    if (is_blend(SubBlend, 1.0f))
    {
        color.a = lerp(graph.a, sub.a, sub.a);
        // 重ねるとアルファも変わるので、それぞれの色に掛かるアルファを、新しいものに直してから重ねる。
        // 色のうち、アルファを超える部分は、光を加えるものなので、そのまま重ねる。
        float3 covered = min(graph.rgb, graph.a);
        float3 scaled = graph.a > 0.0f ? covered * (color.a / graph.a) : 0.0f;
        graph.rgb = premul > 0.0f ? scaled + (graph.rgb - covered) : graph.rgb;
        color.rgb = lerp(graph.rgb, sub.rgb * coverage_of(color, premul), sub.a);
    }
    return color;
}

#ifdef LIGHTING
// 法線マップを使った、ビュー座標での面の向き。長さは1。
float3 map_normal(float2 uv, float3 normal, float3 tangent, float3 binormal)
{
    float3 value = NormalMap.Sample(NormalSampler, uv).rgb * 2.0f - 1.0f;
    normal = unit(normal);
    float3 mapped = unit(tangent) * value.x + unit(binormal) * value.y + normal * value.z;
    return UseNormalMap > 0.0f ? unit(mapped) : normal;
}

float largest(float3 value)
{
    return max(value.r, max(value.g, value.b));
}

// 色を、最も大きい成分が1になる明るさにする。暗い色は白にする。
// 原典の、`RGBtoVMaxRGBVolumeTexture`を読む処理に当たる。
float3 vivid(float3 color)
{
    color = saturate(color);
    float size = largest(color);
    return size < 0.0625f ? 1.0f : color / size;
}

float4 grad_color(Texture2D grad, SamplerState grad_sampler, float value, float is_opaque)
{
    return opaque_if(grad.SampleLevel(grad_sampler, saturate(value).xx, 0.0f), is_opaque);
}

// ライトの光から、面の色を求める。`graph`はディフューズマップの色、`diffuse`と`specular`は材質か頂点の色。
// アルファには、ディフューズマップのアルファと、乗算する画像のアルファが入る。
float4 shade_material(
    float4 graph, Lit lit, float2 uv, float3 normal, float3 diffuse, float3 specular, float premul)
{
    float4 specular_map = opaque_if(SpecularMap.Sample(SpecularSampler, uv), SpecularOpaque);
    specular *= specular_map.rgb;
    float4 color = graph;
    if (is_blend(Shading, 1.0f))
    {
        float4 grad = grad_color(
            DiffuseGrad, DiffuseGradSampler, largest(lit.diffuse + lit.ambient), DiffuseGradOpaque);
        color.rgb *= vivid(lit.diffuse) * diffuse;
        color = blend_color(color, grad, DiffuseGradBlend, premul);
        color = scale_alpha(color, is_blend(DiffuseGradBlend, 3.0f) ? grad.a : 1.0f, premul);

        float4 shine = grad_color(
            SpecularGrad, SpecularGradSampler, largest(lit.specular), SpecularGradOpaque);
        shine.rgb *= vivid(lit.specular) * specular;
        shine.a = HasSpecularMap > 0.0f ? specular_map.a : shine.a;
        color = blend_color(color, shine, SpecularGradBlend, premul);
    }
    else if (is_blend(Shading, 2.0f))
    {
        float3 grad = grad_color(DiffuseGrad, DiffuseGradSampler, lit.angle, 1.0f).rgb;
        float3 light = saturate(lit.light * diffuse + lit.ambient) * grad;
        color.rgb *= saturate(light + lit.specular * specular);

        float4 sphere = opaque_if(
            SphereMap.Sample(SphereSampler, normal.xy * float2(0.5f, -0.5f) + 0.5f), SphereOpaque);
        color = blend_color(color, sphere, SphereBlend, premul);
        color = scale_alpha(color, is_blend(SphereBlend, 3.0f) ? sphere.a : 1.0f, premul);
    }
    else
    {
        color.rgb *= lit.diffuse * diffuse + lit.ambient;
        color.rgb += lit.specular * specular * coverage_of(color, premul);
    }
    return color;
}
#endif
