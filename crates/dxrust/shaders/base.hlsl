// 描画の基本のシェーダー。`DRAW_3D`を定義すると、3D描画用になる。
// さらに`VERTEX_LIGHTING`か`PIXEL_LIGHTING`を定義し、`lighting.hlsl`を前に置くと、頂点か画素ごとにライトを計算する。
// `DRAW_3D`と`SHADOW_MAP`を定義すると、色の代わりに深度を出力する、シャドウマップへの描画用になる。
// `DRAW_3D`と`VERTEX_BUFFER`を定義すると、`vs_main`が、頂点バッファの変換前の頂点を受け取る。
// さらに`SKINNING`を定義すると、頂点をボーンの行列で変形する。
// `OUTLINE`を定義すると、頂点を法線の向きに動かす。ライトは計算しない。
// `NORMAL_DEPTH`を定義し、`lighting.hlsl`を前に置くと、色の代わりに、ビュー座標での法線と位置を出力する。
// `MATERIAL_MAPS`を定義し、`model_material.hlsl`を前に置くと、モデルの材質の、2枚目以降の画像も使う。
// この4つは、`DRAW_3D`と`VERTEX_BUFFER`も定義するときだけに使う。
// `BLEND_GRAPH`を定義すると、2D描画で、画像にブレンド画像を合成する。`DRAW_3D`と同時には定義しない。
// 原典の`Base_PS.hlsl`の`ps_normal`と`ps_blend_…`の種類を、定数で切り替える。計算の順序は、`ps_normal`と同じ。
// ただし3D描画でも、アルファが掛かった色の計算は、2D描画と同じにする。

cbuffer Constants : register(b0)
{
    // 頂点の座標をクリップ座標に変換する行列。X、Y、Z座標を順に1行目から3行目に掛け、4行目を足す。
    // 2D描画では、3行目と、結果のZを使わない。
    float4 PositionX;
    float4 PositionY;
    float4 PositionZ;
    float4 PositionOrigin;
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
    // 0より大きければ、アルファが掛かった色として扱う。
    float PremulAlpha;
    // シャドウマップへの描画で、アルファがこの値より小さい画素を描かない。
    float ShadowAlpha;
    // 0より大きければ、射影の結果の深度は、手前が1、奥が0になっている。シャドウマップへの描画だけに使う。
    float ReversedZ;
    // 0より大きければ、最後に、色にアルファを掛ける。
    float MulAlpha;
#ifdef DRAW_3D
    // 画像の座標のUとVを求める係数。U、V、1を順に掛けて足す。
    float3 TextureU;
    // 頂点の色を使うなら1、使わないなら0。
    float UseVertexDiffuse;
    float3 TextureV;
    // 頂点の鏡面反射光の色を使うなら1、使わないなら0。
    float UseVertexSpecular;
    // 頂点の色の代わりに使う、マテリアルの色。頂点の色を使うなら0。
    float4 MaterialDiffuse;
    float3 MaterialSpecular;
    float Reserved2;
    // フォグの色。先に`DepthFog`、次に`HeightFog`を掛ける。
    float3 DepthFogColor;
    float Reserved3;
    float3 HeightFogColor;
    float Reserved4;
    // フォグの距離の基準と倍率。Xは視点からの奥行き、Yはワールド座標のY座標のフォグの値。
    // `(FogBase - 距離) * FogScale`から、次の2つの値で選んだ方法で、元の色が残る割合を求める。
    float2 FogBase;
    float2 FogScale;
    // 0より大きければ、割合が距離に比例する。それ以外では、指数関数で減る。
    float2 FogLinear;
    // 0より大きければ、指数を2乗する。
    float2 FogSquare;
#endif
#ifdef BLEND_GRAPH
    // 画像の座標か画面の座標を、ブレンド画像の座標にするために、掛ける値と足す値。
    float2 BlendScale;
    float2 BlendOffset;
    // ブレンド画像の座標の範囲。
    float2 BlendMin;
    float2 BlendMax;
    // 画像の色とアルファを、ブレンド画像に置き換える割合。
    float BlendRatio;
    // ブレンド画像のアルファから、描く割合を求めるために、掛ける値と足す値。
    float RateScale;
    float RateOffset;
    // 0より大きければ、ブレンド画像の座標を、画面の座標から求める。
    float BlendScreen;
#endif
};

#ifdef VERTEX_BUFFER
// 頂点バッファの頂点を、ほかの描画で渡す頂点と同じ値にするための定数。
cbuffer VertexBuffer : register(b3)
{
    // 変換前の座標のX、Y、Z、1に順に掛けて足すと、ビュー座標と、ワールド座標のY座標になる。
    float4 LocalX;
    float4 LocalY;
    float4 LocalZ;
    float4 LocalOrigin;
    // 変換前の法線のX、Y、Zに順に掛けて足すと、ビュー座標での向きになる。
    float3 NormalX;
    // 輪郭線の太さ。変換前の座標での長さ。
    float OutlineWidth;
    float3 NormalY;
    // 輪郭線の太さの下限。ビュー座標での長さ。
    float OutlineMinWidth;
    float3 NormalZ;
    float BufferReserved2;
    // 頂点の色に掛ける値と、その後に足す値。マテリアルの色を使うなら、掛ける値は0。
    float4 DiffuseScale;
    float4 DiffuseOffset;
    // 頂点の鏡面反射光の色に掛ける値と、その後に足す値。
    float3 SpecularScale;
    float BufferReserved3;
    float3 SpecularOffset;
    float BufferReserved4;
};
#endif

#ifdef SKINNING
// ボーンごとの、`LocalX`から`LocalOrigin`に当たる行列。`LocalX`から`NormalZ`の代わりに使う。
#define BONE_NUM 54
cbuffer SkinBones : register(b2)
{
    float4 Bones[BONE_NUM * 4];
};
#endif

#if defined(LIGHTING) || defined(OUTLINE)
#define USE_NORMAL
#endif
// ビュー座標での位置と法線を、画素ごとに使うか。
#if defined(PIXEL_LIGHTING) || defined(NORMAL_DEPTH)
#define PIXEL_SURFACE
#endif

// 等しいとみなすアルファの差。形式の変換の誤差より大きく、8ビットの値の積の最小の差(1/65025)より小さい。
static const float ALPHA_EPSILON = 0.000001f;

Texture2D Graph : register(t0);
SamplerState GraphSampler : register(s0);
#ifdef BLEND_GRAPH
Texture2D BlendGraph : register(t1);
#endif

struct Vertex
{
    // 2D描画では、画面の座標、Z値、視点からの奥行き。3D描画では、ビュー座標とワールド座標のY座標。
    // 頂点バッファでは、変換前の座標と1。
    float4 position : POSITION;
    float2 uv : TEXCOORD0;
    float4 diffuse : COLOR0;
#ifdef USE_NORMAL
    float3 normal : NORMAL;
#endif
#ifdef LIGHTING
    float3 specular : SPECULAR;
#endif
#ifdef SKINNING
    // 影響を受けるボーンの番号と、合計が1になる影響の強さ。
    uint4 bones0 : BLENDINDICES0;
    uint4 bones1 : BLENDINDICES1;
    float4 weights0 : BLENDWEIGHT0;
    float4 weights1 : BLENDWEIGHT1;
#endif
#ifdef MATERIAL_MAPS
    // 2枚目のディフューズマップの座標。
    float2 sub_uv : TEXCOORD1;
#ifdef LIGHTING
    float3 tangent : TANGENT;
    float3 binormal : BINORMAL;
#endif
#endif
};

struct Pixel
{
    float4 position : SV_Position;
    float2 uv : TEXCOORD0;
#ifdef DRAW_3D
    // ビュー座標のZ座標と、ワールド座標のY座標。シャドウマップへの描画では、クリップ座標のZとW。
    float2 distances : TEXCOORD1;
    // 機能レベル10.0未満で1より大きい値を渡せるように、`COLOR`を使わない。
    float4 diffuse : TEXCOORD2;
#else
#ifdef BLEND_GRAPH
    // ブレンド画像の座標。
    float2 blend_uv : TEXCOORD1;
#endif
    float4 diffuse : COLOR0;
#endif
#ifdef LIGHTING
    float3 specular : TEXCOORD3;
#endif
#ifdef PIXEL_SURFACE
    float3 view_position : TEXCOORD4;
    float3 normal : TEXCOORD5;
#endif
#ifdef MATERIAL_MAPS
    float2 sub_uv : TEXCOORD6;
#ifdef PIXEL_SURFACE
    float3 tangent : TEXCOORD7;
    float3 binormal : TEXCOORD8;
#endif
#endif
};

#ifdef SKINNING
struct Transform
{
    float4 rows[4];
};

void add_bone(inout Transform transform, uint bone, float weight)
{
    [unroll]
    for (int i = 0; i < 4; i++)
    {
        transform.rows[i] += Bones[bone * 4 + i] * weight;
    }
}

// 頂点に影響するボーンの行列を、影響の強さで混ぜる。
Transform blend_bones(Vertex input)
{
    Transform transform = (Transform)0;
    [unroll]
    for (int i = 0; i < 4; i++)
    {
        add_bone(transform, input.bones0[i], input.weights0[i]);
        add_bone(transform, input.bones1[i], input.weights1[i]);
    }
    return transform;
}

// 面に垂直なままになるように、法線を変換する。`lighting.rs`の`NormalTransform`と同じ計算。
float3 transform_normal(Transform transform, float3 normal)
{
    float3 x = transform.rows[0].xyz;
    float3 y = transform.rows[1].xyz;
    float3 z = transform.rows[2].xyz;
    // 積があふれないように、先に大きさをそろえる。
    float3 largest = max(max(abs(x), abs(y)), abs(z));
    float scale = 1.0f / max(max(largest.x, max(largest.y, largest.z)), 1e-30f);
    x *= scale;
    y *= scale;
    z *= scale;
    float3 normal_x = cross(y, z);
    float3 result = normal.x * normal_x + normal.y * cross(z, x) + normal.z * cross(x, y);
    return dot(x, normal_x) < 0.0f ? -result : result;
}
#endif

#ifdef OUTLINE
// 輪郭線にするために頂点を動かす量。`direction`は、長さが1の法線を、座標と同じ行列で変換したもの。`model.rs`の`moved_points`と同じ計算。
float4 outline_offset(float4 direction)
{
    // 2乗が0にならないように、先に大きさをそろえる。
    float largest = max(max(abs(direction.x), abs(direction.y)), max(abs(direction.z), 1e-30f));
    float size = length(direction.xyz / largest) * largest;
    return size > 0.0f ? direction * max(OutlineWidth, OutlineMinWidth / size) : 0.0f;
}
#endif

#if defined(MATERIAL_MAPS) && defined(LIGHTING)
// 面に沿う向きを、座標と同じ行列で変換する。長さは1にする。
float3 transform_direction(float4 rows[4], float3 direction)
{
    float3 result =
        direction.x * rows[0].xyz + direction.y * rows[1].xyz + direction.z * rows[2].xyz;
    // 2乗があふれたり0になったりしないように、先に大きさをそろえる。
    float size = max(max(abs(result.x), abs(result.y)), max(abs(result.z), 1e-30f));
    return unit(result / size);
}
#endif

Pixel vs_main(Vertex input)
{
    Pixel output;
#ifdef SKINNING
    Transform transform = blend_bones(input);
    input.position = input.position.x * transform.rows[0] + input.position.y * transform.rows[1]
        + input.position.z * transform.rows[2] + transform.rows[3];
#ifdef OUTLINE
    input.position += outline_offset(
        input.normal.x * transform.rows[0] + input.normal.y * transform.rows[1]
        + input.normal.z * transform.rows[2]);
#endif
#ifdef LIGHTING
    input.normal = transform_normal(transform, input.normal);
#ifdef MATERIAL_MAPS
    input.tangent = transform_direction(transform.rows, input.tangent);
    input.binormal = transform_direction(transform.rows, input.binormal);
#endif
#endif
#elif defined(VERTEX_BUFFER)
    input.position = input.position.x * LocalX + input.position.y * LocalY
        + input.position.z * LocalZ + input.position.w * LocalOrigin;
#ifdef OUTLINE
    input.position += outline_offset(
        input.normal.x * LocalX + input.normal.y * LocalY + input.normal.z * LocalZ);
#endif
#ifdef LIGHTING
    input.normal = input.normal.x * NormalX + input.normal.y * NormalY + input.normal.z * NormalZ;
#ifdef MATERIAL_MAPS
    float4 rows[4] = { LocalX, LocalY, LocalZ, LocalOrigin };
    input.tangent = transform_direction(rows, input.tangent);
    input.binormal = transform_direction(rows, input.binormal);
#endif
#endif
#endif
#ifdef VERTEX_BUFFER
#ifdef PIXEL_SURFACE
    // 頂点の間で、向きを同じ重みで補間させる。
    input.normal = unit(input.normal);
#endif
#endif
    output.position = input.position.x * PositionX + input.position.y * PositionY + PositionOrigin;
#ifdef DRAW_3D
    output.position += input.position.z * PositionZ;
    float3 uv = float3(input.uv, 1.0f);
    output.uv = float2(dot(uv, TextureU), dot(uv, TextureV));
#ifdef MATERIAL_MAPS
    float3 sub_uv = float3(input.sub_uv, 1.0f);
    output.sub_uv = float2(dot(sub_uv, TextureU), dot(sub_uv, TextureV));
#endif
#ifdef SHADOW_MAP
    output.distances = output.position.zw;
#else
    output.distances = input.position.zw;
#endif
#ifdef VERTEX_BUFFER
    output.diffuse = input.diffuse * DiffuseScale + DiffuseOffset;
#else
    output.diffuse = input.diffuse * UseVertexDiffuse + MaterialDiffuse;
#endif
#else
    // 画面の位置を変えずに、画像の座標と色を、奥行きに合わせて補間させる。
    output.position *= input.position.w;
    // Wで割った後のZ値を、変換行列によらず、頂点の値にする。
    output.position.z = input.position.z * output.position.w;
    output.uv = input.uv;
#ifdef BLEND_GRAPH
    output.blend_uv = (BlendScreen > 0.0f ? input.position.xy : input.uv) * BlendScale + BlendOffset;
#endif
    output.diffuse = input.diffuse;
#endif
#ifdef LIGHTING
#ifdef VERTEX_BUFFER
    output.specular = input.specular * SpecularScale + SpecularOffset;
#else
    output.specular = input.specular * UseVertexSpecular + MaterialSpecular;
#endif
#endif
#ifdef PIXEL_SURFACE
    output.view_position = input.position.xyz;
    output.normal = input.normal;
#ifdef MATERIAL_MAPS
    output.tangent = input.tangent;
    output.binormal = input.binormal;
#endif
#endif
#ifdef VERTEX_LIGHTING
    Shaded shaded = light_surface(input.position.xyz, input.normal, output.diffuse.rgb, output.specular);
    output.diffuse.rgb = shaded.diffuse;
    output.specular = shaded.specular;
#endif
    return output;
}

#ifdef NORMAL_DEPTH
struct Output
{
    // ビュー座標での法線。-1から1の成分を、0から1にする。
    float4 normal : SV_Target0;
    // ビュー座標での位置。
    float4 position : SV_Target1;
};

Output ps_main(Pixel input)
#else
float4 ps_main(Pixel input) : SV_Target
#endif
{
    float4 graph = Graph.Sample(GraphSampler, input.uv);
    // 描く割合。不透明度に掛ける。
    float rate = 1.0f;
#ifdef BLEND_GRAPH
    float4 blend = BlendGraph.Sample(GraphSampler, clamp(input.blend_uv, BlendMin, BlendMax));
    graph = lerp(graph, blend, BlendRatio);
    rate = saturate(blend.a * RateScale + RateOffset);
    // アルファを使わない混ぜ方でも、描かない部分が残らないようにする。8ビットの最小の値の半分を境にする。
    clip(rate - 0.5f / 255.0f);
#endif
#ifdef MATERIAL_MAPS
    graph = blend_sub_graph(graph, input.sub_uv, PremulAlpha);
#ifdef PIXEL_SURFACE
    input.normal = map_normal(input.uv, input.normal, input.tangent, input.binormal);
#endif
#endif
    graph.rgb = IgnoreGraphColor > 0.0f ? float3(1.0f, 1.0f, 1.0f) : graph.rgb;
    graph.rgb = Inverse > 0.0f ? 1.0f - graph.rgb : graph.rgb;

#ifdef DRAW_3D
    // アルファが掛かった色には、同じようにアルファを掛けた鏡面反射光とフォグの色を混ぜる。
    float coverage = PremulAlpha > 0.0f && IgnoreGraphAlpha <= 0.0f ? graph.a : 1.0f;
#endif
#if defined(MATERIAL_MAPS) && defined(PIXEL_LIGHTING)
    float4 color = shade_material(graph, total_light(input.view_position, input.normal), input.uv,
        input.normal, input.diffuse.rgb, input.specular, PremulAlpha);
    // 乗算する画像のアルファも、色に掛かっている。
    graph.a = color.a;
    coverage = coverage_of(color, PremulAlpha);
    color.a *= input.diffuse.a * rate;
#else
#ifdef PIXEL_LIGHTING
    Shaded shaded = light_surface(input.view_position, input.normal, input.diffuse.rgb, input.specular);
    input.diffuse.rgb = shaded.diffuse;
    input.specular = shaded.specular;
#endif

    float4 color = graph * input.diffuse;
    color.a = (IgnoreGraphAlpha > 0.0f ? input.diffuse.a : color.a) * rate;
#ifdef LIGHTING
    color.rgb += input.specular * coverage;
#endif
#endif
    color.rgb *= Multiplier;
    color = MulBlend > 0.0f ? lerp(1.0f, color, color.a) : color;

    float difference = color.a - AlphaRef;
    float drawn = difference < -ALPHA_EPSILON ? AlphaTest.x
        : difference > ALPHA_EPSILON ? AlphaTest.z
        : AlphaTest.y;
    clip(drawn - 0.5f);

#ifdef SHADOW_MAP
    clip(color.a - ShadowAlpha);
    float depth = input.distances.x / input.distances.y;
    return float4(ReversedZ > 0.0f ? 1.0f - depth : depth, 0.0f, 0.0f, 1.0f);
#elif defined(NORMAL_DEPTH)
    Output output;
    output.normal = float4(unit(input.normal) * 0.5f + 0.5f, 1.0f);
    output.position = float4(input.view_position, 1.0f);
    return output;
#else
#ifdef DRAW_3D
    float2 rest = (FogBase - input.distances) * FogScale;
    float2 exponent = max(rest, 0.0f);
    exponent = FogSquare > 0.0f ? exponent * exponent : exponent;
    float2 fog = 1.0f - (FogLinear > 0.0f ? saturate(rest) : exp(-exponent));
    color.rgb = lerp(color.rgb, DepthFogColor * coverage, fog.x);
    color.rgb = lerp(color.rgb, HeightFogColor * coverage, fog.y);
#endif

    color.rgb += PremulAlpha > 0.0f ? AddColor * graph.a : AddColor;
    color.rgb *= PremulAlpha > 0.0f ? input.diffuse.a * rate : 1.0f;
    color.rgb *= MulAlpha > 0.0f ? color.a : 1.0f;
    return color;
#endif
}
