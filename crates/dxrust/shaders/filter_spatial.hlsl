// 周りの画素を使うフィルターのシェーダー。頂点シェーダーは`base.hlsl`のものを使う。
// フィルターの種類ごとに、`filter/spatial.rs`の`Kind`の名前を定義してコンパイルする。
// 定数の並びは、`filter/spatial.rs`と同じにする。

// サンプラーは、座標の間隔が広くても、最も大きいミップマップを読む。
Texture2D Graph : register(t0);
SamplerState GraphSampler : register(s0);
// `SSAO`ではZバッファ、`SSAO_MIX`では遮蔽の色を混ぜる画像。
Texture2D SubGraph : register(t1);

struct Pixel
{
    float4 position : SV_Position;
    float2 uv : TEXCOORD0;
};

#ifdef GAUSS
// `GAUSS`は、読む位置の組の数。
cbuffer Constants : register(b0)
{
    // XYは、中央の画素から組の位置までの、テクスチャの座標の差。Zは重み。最初の1つは、中央の画素だけに使う。
    // 機能レベル9.1の命令の数に収まるように、詰めずに並べる。
    float4 Samples[16];
};

float4 filter(float2 uv)
{
    float4 color = Graph.Sample(GraphSampler, uv) * Samples[0].z;
    // 2画素の境界を線形に補間して読むと、2画素の平均になる。
    [unroll]
    for (int i = 1; i < GAUSS; i++)
    {
        float2 offset = Samples[i].xy;
        float4 pair = Graph.Sample(GraphSampler, uv + offset) + Graph.Sample(GraphSampler, uv - offset);
        color += pair * Samples[i].z;
    }
    return color;
}
#endif

#ifdef DOWN_SCALE
// `DOWN_SCALE`は、読む回数。1回で2×2画素の平均を読む。
cbuffer Constants : register(b0)
{
    // XYは、書き込む画素の中心から読む位置までの、テクスチャの座標の差。
    // 機能レベル9.1の命令の数に収まるように、詰めずに並べる。
    float4 Samples[16];
};

float4 filter(float2 uv)
{
    float4 color = 0.0f;
    [unroll]
    for (int i = 0; i < DOWN_SCALE; i++)
    {
        color += Graph.Sample(GraphSampler, uv + Samples[i].xy);
    }
    return color / DOWN_SCALE;
}
#endif

#if defined(BICUBIC) || defined(LANCZOS3)
cbuffer Constants : register(b0)
{
    // 機能レベル9.1の命令の数に収まるように、詰めずに並べる。
    float4 TextureSize;
    // 隣の画素までの、テクスチャの座標の差。
    float4 PixelSize;
};
#endif

#ifdef BICUBIC
float4 filter(float2 uv)
{
    // 左上側の画素の中心から見た位置(0から1)と、その画素の中心。
    float2 position = uv * TextureSize.xy - 0.5f;
    float2 f = frac(position);
    float2 origin = (position - f + 0.5f) * PixelSize.xy;
    // 3次の畳み込みの重み。Xは横、Yは縦の重み。
    float2 f2 = f * f;
    float2 last = f2 * f - f2;
    float2 weights[4] = {f2 - f - last, last - f2 + 1.0f, f - last, last};
    float4 color = 0.0f;
    [unroll]
    for (int y = 0; y < 4; y++)
    {
        float4 row = 0.0f;
        [unroll]
        for (int x = 0; x < 4; x++)
        {
            row += Graph.Sample(GraphSampler, origin + float2(x - 1, y - 1) * PixelSize.xy) * weights[x].x;
        }
        color += row * weights[y].y;
    }
    return color;
}
#endif

#ifdef LANCZOS3
static const float PI = 3.14159265f;

float4 filter(float2 uv)
{
    // 左上側の画素の中心から見た位置(0から1)と、その画素の中心。
    float2 f = frac(uv * TextureSize.xy - 0.5f);
    float2 origin = uv - f * PixelSize.xy;
    // 画素の中心では0で割ることになるので、少しずらす。ほかの画素の重みは、ほとんど0になる。
    f = clamp(f, 0.0001f, 0.9999f);
    float2 sine, cosine;
    sincos(f * PI / 3.0f, sine, cosine);
    // sinc(x) * sinc(x / 3)の重み。Xは横、Yは縦の重み。
    // sin(PI * x)の大きさは、すべての画素で同じなので、符号だけを残して省く。
    // sin((k - f) * PI / 3)は、加法定理で求める。
    float2 weights[6];
    float2 total = 0.0f;
    [unroll]
    for (int i = 0; i < 6; i++)
    {
        float k = i - 2;
        float2 distance = k - f;
        float2 value = (sin(k * PI / 3.0f) * cosine - cos(k * PI / 3.0f) * sine) / (distance * distance);
        weights[i] = i % 2 == 0 ? value : -value;
        total += weights[i];
    }
    float4 color = 0.0f;
    [unroll]
    for (int y = 0; y < 6; y++)
    {
        float4 row = 0.0f;
        [unroll]
        for (int x = 0; x < 6; x++)
        {
            row += Graph.Sample(GraphSampler, origin + float2(x - 2, y - 2) * PixelSize.xy) * weights[x].x;
        }
        color += row * weights[y].y;
    }
    // 重みの合計が1になるように調整する。
    return color / (total.x * total.y);
}
#endif

#ifdef BILATERAL_BLUR
cbuffer Constants : register(b0)
{
    float2 TextureSize;
};

// 中央の画素から、縦と横のそれぞれで使う画素の数。
static const int RADIUS = 4;
// これより小さいアルファでは、色がないとみなす。
static const float MIN_ALPHA = 0.001f;

// 処理する色。4番目は、色があれば1、なければ0。
float4 surface_color(float4 color)
{
#ifdef PREMUL_ALPHA
    return color.a < MIN_ALPHA ? 0.0f : float4(color.rgb / color.a, 1.0f);
#else
    return float4(color.rgb, 1.0f);
#endif
}

float4 filter(float2 uv)
{
    int2 pixel = int2(uv * TextureSize);
    int2 last = int2(TextureSize) - 1;
    float4 source = Graph.Load(int3(pixel, 0));
    float4 center = surface_color(source);
    float4 total = 0.0f;
    [loop]
    for (int y = -RADIUS; y <= RADIUS; y++)
    {
        [loop]
        for (int x = -RADIUS; x <= RADIUS; x++)
        {
            int2 position = clamp(pixel + int2(x, y), 0, last);
            float4 color = surface_color(Graph.Load(int3(position, 0)));
            float3 difference = color.rgb - center.rgb;
            // 距離の標準偏差は32画素、色の差の標準偏差は0.25。
            float weight = exp(-(x * x + y * y) / 2048.0f - dot(difference, difference) * 8.0f);
            total += float4(color.rgb, 1.0f) * (weight * color.a);
        }
    }
    float3 rgb = center.a > 0.0f ? total.rgb / total.a : 0.0f;
#ifdef PREMUL_ALPHA
    rgb *= source.a;
#endif
    return float4(rgb, source.a);
}
#endif

#ifdef SSAO
cbuffer Constants : register(b0)
{
    // Zバッファの画素の座標とZ値を、ビュー座標に変換する行列。X、Y、Z座標を順に1行目から3行目に掛け、4行目を足す。
    float4 ToView[4];
    // ビュー座標を、Zバッファの画素の座標に変換する行列。
    float4 ToPixel[4];
    // 法線の画像の画素から、対応するZバッファの画素までの差。
    float2 DepthOffset;
    // 法線の画像のテクスチャの大きさ。
    float2 TextureSize;
    // 使うZバッファの範囲の、左上と右下の画素。
    float2 DepthFirst;
    float2 DepthLast;
    float KernelRadius;
    float MinDistance;
    float MaxDistance;
    float Strength;
    // ビュー座標のZ座標の差に掛け、手前のクリップ面から奥のクリップ面までを1とする倍率。
    float DistanceScale;
};

static const float PI = 3.14159265f;
static const int KERNEL_SIZE = 64;

float3 view_position(int2 pixel)
{
    float depth = SubGraph.Load(int3(pixel, 0)).r;
    float2 center = pixel + 0.5f;
    float4 position = center.x * ToView[0] + center.y * ToView[1] + depth * ToView[2] + ToView[3];
    return position.xyz / position.w;
}

float4 filter(float2 uv)
{
    int2 pixel = int2(uv * TextureSize);
    float3 normal = Graph.Load(int3(pixel, 0)).rgb * 2.0f - 1.0f;
    int2 depth_pixel = pixel + int2(DepthOffset);
    float3 origin = view_position(depth_pixel);

    // 長さがほとんどない法線では向きが決まらないので、遮蔽しない。
    float square = dot(normal, normal);
    bool valid = square > 0.0001f;
    normal = valid ? normal / sqrt(square) : float3(0.0f, 0.0f, 1.0f);
    // 法線に垂直な2つの向き。調べる位置を、4×4画素の中で違う角度に回し、次のぼかしで平均する。
    float3 axis = abs(normal.x) < 0.7f ? float3(1.0f, 0.0f, 0.0f) : float3(0.0f, 1.0f, 0.0f);
    float3 tangent = normalize(cross(axis, normal));
    float3 binormal = cross(normal, tangent);
    int2 tile = (depth_pixel - int2(DepthFirst)) & 3;
    float sine, cosine;
    sincos((tile.x + tile.y * 4) * (PI / 8.0f), sine, cosine);
    float3 right = tangent * cosine + binormal * sine;
    float3 up = binormal * cosine - tangent * sine;

    float occlusion = 0.0f;
    [unroll]
    for (int i = 0; i < KERNEL_SIZE; i++)
    {
        // 法線の側の半球の中に散らした位置。中心の近くほど多い。偏りの少ない数列で、向きを決める。
        float height = frac(0.5f + i * 0.56984029f);
        float angle = frac(i * 0.75487767f) * 2.0f * PI;
        float rate = float(i) / KERNEL_SIZE;
        float radius = lerp(0.1f, 1.0f, rate * rate);
        float width = sqrt(1.0f - height * height);
        float3 direction = float3(cos(angle) * width, sin(angle) * width, height) * radius;

        float3 offset = right * direction.x + up * direction.y + normal * direction.z;
        float3 position = origin + offset * KernelRadius;
        float4 projected = position.x * ToPixel[0] + position.y * ToPixel[1] + position.z * ToPixel[2] + ToPixel[3];
        // 視点より後ろの位置は、画面に映らない。
        bool visible = projected.w > 0.0f;
        float2 screen = projected.xy / (visible ? projected.w : 1.0f);
        int2 found = int2(clamp(floor(screen), DepthFirst, DepthLast));
        // 映っているものより、どれだけ奥にあるか。
        float distance = (position.z - view_position(found).z) * DistanceScale;
        occlusion += visible && distance > MinDistance && distance < MaxDistance ? 1.0f : 0.0f;
    }
    float bright = valid ? saturate(1.0f - occlusion / KERNEL_SIZE * Strength) : 1.0f;
    return float4(bright, 0.0f, 0.0f, 1.0f);
}
#endif

#ifdef SSAO_BLUR
cbuffer Constants : register(b0)
{
    float2 TextureSize;
};

float4 filter(float2 uv)
{
    int2 pixel = int2(uv * TextureSize);
    int2 last = int2(TextureSize) - 1;
    float total = 0.0f;
    [unroll]
    for (int y = -2; y <= 2; y++)
    {
        [unroll]
        for (int x = -2; x <= 2; x++)
        {
            total += Graph.Load(int3(clamp(pixel + int2(x, y), 0, last), 0)).r;
        }
    }
    return float4(total / 25.0f, 0.0f, 0.0f, 1.0f);
}
#endif

#ifdef SSAO_MIX
cbuffer Constants : register(b0)
{
    float3 OcclusionColor;
    float OcclusionPower;
    float2 TextureSize;
    // `Graph`の画素から、対応する`SubGraph`の画素までの差。
    float2 ColorOffset;
};

float4 filter(float2 uv)
{
    int2 pixel = int2(uv * TextureSize);
    float bright = Graph.Load(int3(pixel, 0)).r;
    float3 color = SubGraph.Load(int3(pixel + int2(ColorOffset), 0)).rgb;
    // 0の累乗は、指数が0のときだけ1になる。
    float rate = bright > 0.0f ? pow(bright, OcclusionPower) : OcclusionPower > 0.0f ? 0.0f : 1.0f;
    return float4(lerp(OcclusionColor, color, rate), 1.0f);
}
#endif

float4 ps_main(Pixel input) : SV_Target
{
    return filter(input.uv);
}
