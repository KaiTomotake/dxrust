// ライトの計算。`base.hlsl`の前に置いてコンパイルする。さらに前に`shadow.hlsl`を置くと、影を付ける。
// 原典の`Base_3D_PixelLighting_PS.hlsl`などに当たる。座標と向きは、すべてビュー座標で表す。

// 同時に計算するライトの数の上限。`lighting.rs`の`LIGHT_NUM`と同じ。
#define LIGHT_NUM 6

// 平行光源は、`lighting.rs`が、距離と角度で弱まらない値にする。
struct Light
{
    // スポットライトの光の進む向き。長さは1。ほかの光源では0。
    float3 Direction;
    // `(スポットライトの向きとの角度の余弦 - SpotBase) * SpotScale`を、0から1の範囲にして光の強さに掛ける。
    float SpotBase;
    // 光源の位置。平行光源では、光の来る向き。
    float3 Position;
    float SpotScale;
    float3 Diffuse;
    // 位置を持つ光源なら1、平行光源なら0。
    float Positional;
    float3 Specular;
    // 光が届く距離の2乗。
    float RangePow2;
    // マテリアルの色を掛けた環境光。
    float3 Ambient;
    float LightReserved0;
    // 距離の0乗、1乗、2乗に掛ける、減衰の係数。
    float3 Attenuation;
    float LightReserved1;
    // シャドウマップごとに、影を付けないなら1、付けるなら0。
    float3 ShadowDisabled;
    float LightReserved2;
};

cbuffer Lighting : register(b1)
{
    // 視点の方向。`xyz - 座標 * w`の向きになる。
    float4 Eye;
    // ライトによらない色。
    float3 AmbientEmissive;
    // 鏡面反射光の鋭さ。
    float Power;
    // 光の当たる角度による拡散反射光の弱まり方。角度の余弦から`b = max(余弦 * x + y, 0)`を求め、`b * (b * z + w)`を掛ける。
    float4 Angle;
    // `Lights`のうち、使う要素の数。残りの要素の色は0。
    float LightNum;
    float3 LightingReserved;
    Light Lights[LIGHT_NUM];
};

// 面に当たる光の色。
struct Lit
{
    float3 diffuse;
    float3 ambient;
    float3 specular;
#ifdef MATERIAL_MAPS
    // 当たる角度と影によらない、拡散反射光の色。
    float3 light;
    // 光の当たる角度と影による、拡散反射光の強さ。
    float angle;
#endif
};

// 面の色。
struct Shaded
{
    // 画像の色を掛ける色。
    float3 diffuse;
    // 画像の色によらず足す色。
    float3 specular;
};

// 長さの2乗から、長さを1にするために掛ける値を求める。長さが0なら、0のままになる有限の値にする。
float inverse_length(float length_pow2)
{
    return rsqrt(max(length_pow2, 1e-30f));
}

float3 unit(float3 value)
{
    return value * inverse_length(dot(value, value));
}

// 1つのライトの光を`lit`に足す。`shadow`は、拡散反射光と鏡面反射光が、影にならずに残る割合。
void add_light(inout Lit lit, Light light, float3 position, float3 normal, float3 eye, float shadow)
{
    float3 offset = light.Position - position * light.Positional;
    // 計算の途中であふれないように、上限を設ける。
    float distance_pow2 = min(dot(offset, offset), 1e36f);
    float inverse_distance = inverse_length(distance_pow2);
    float3 source = offset * inverse_distance;

    float3 powers = float3(1.0f, distance_pow2 * inverse_distance, distance_pow2);
    float strength = step(distance_pow2, light.RangePow2) / max(dot(light.Attenuation, powers), 1e-6f);

    float3 angles = float3(
        (dot(-source, light.Direction) - light.SpotBase) * light.SpotScale,
        dot(normal, source) * Angle.x + Angle.y,
        dot(normal, unit(eye + source)));
    angles = saturate(angles);
    strength *= angles.x;

    lit.ambient += light.Ambient * strength;
#ifdef MATERIAL_MAPS
    lit.light += light.Diffuse * strength;
#endif
    strength *= shadow;
    float diffuse_strength = angles.y * (angles.y * Angle.z + Angle.w) * strength;
#ifdef MATERIAL_MAPS
    lit.angle += diffuse_strength;
#endif
    lit.diffuse += light.Diffuse * diffuse_strength;
    lit.specular += light.Specular * (pow(angles.z, Power) * strength);
}

// `position`にある、向きが`normal`の面に当たる、すべてのライトの光を足す。
Lit total_light(float3 position, float3 normal)
{
    normal = unit(normal);
    float3 eye = unit(Eye.xyz - position * Eye.w);
    Lit lit = (Lit)0;
    lit.ambient = AmbientEmissive;
#ifdef SHADOW
    float3 rates = shadow_rates(position);
#endif
#ifdef PIXEL_LIGHTING
    [loop]
    for (int i = 0; i < (int)LightNum; i++)
#else
    // 機能レベル10.0未満では、繰り返しの回数を変えられない。
    [unroll]
    for (int i = 0; i < LIGHT_NUM; i++)
#endif
    {
        float shadow = 1.0f;
#ifdef SHADOW
        float3 light_rates = max(rates, Lights[i].ShadowDisabled);
        shadow = light_rates.x * light_rates.y * light_rates.z;
#endif
        add_light(lit, Lights[i], position, normal, eye, shadow);
    }
    return lit;
}

// `position`にある、向きが`normal`の面の色を求める。
Shaded light_surface(float3 position, float3 normal, float3 diffuse, float3 specular)
{
    Lit lit = total_light(position, normal);
    Shaded shaded;
    shaded.diffuse = lit.diffuse * diffuse + lit.ambient;
    shaded.specular = lit.specular * specular;
    return shaded;
}
