// 画素ごとに色を変えるフィルターのシェーダー。頂点シェーダーは`base.hlsl`のものを使う。
// フィルターの種類ごとに、`filter/color.rs`の`Kind`の名前を定義してコンパイルする。
// `PREMUL_ALPHA`も定義すると、アルファが掛かった色を、アルファで割ってから処理し、最後に掛け直す。

Texture2D Graph : register(t0);
SamplerState GraphSampler : register(s0);
// グラデーションマップか、UとVの画像。
Texture2D SubGraph : register(t1);

struct Pixel
{
    float4 position : SV_Position;
    float2 uv : TEXCOORD0;
};

// 等しいとみなす明るさの差。計算の誤差より大きく、8ビットの色の明るさの最小の差(0.001/255)より小さい。
static const float BRIGHT_EPSILON = 0.000001f;
// これより小さいアルファでは、色を黒とみなす。
static const float MIN_ALPHA = 0.001f;

float luminance(float3 rgb)
{
    return dot(rgb, float3(0.299f, 0.587f, 0.114f));
}

float4 divide_alpha(float4 color)
{
    color.rgb = color.a < MIN_ALPHA ? 0.0f : color.rgb / color.a;
    return color;
}

// HSLの明度と彩度を変えても、同じ色相の色は、明度の軸からの差が色の幅(最大と最小の成分の差)に比例する。
// 彩度は、色の幅を、その明度での最大の幅で割ったもの。
float lightness(float3 rgb)
{
    float high = max(rgb.r, max(rgb.g, rgb.b));
    float low = min(rgb.r, min(rgb.g, rgb.b));
    return (high + low) * 0.5f;
}

float max_range(float lightness)
{
    return 1.0f - abs(lightness * 2.0f - 1.0f);
}

#ifdef MONO
cbuffer Constants : register(b0)
{
    // 青と赤の色差から求めた、明るさに足す色。
    float3 Tint;
};

float4 convert(float4 color, float2 uv)
{
    color.rgb = luminance(color.rgb) + Tint;
    return color;
}
#endif

#ifdef BRIGHT_CLIP
cbuffer Constants : register(b0)
{
    float4 FillColor;
    float Threshold;
    // 基準より明るい画素を除くなら1、暗い画素を除くなら-1。
    float Direction;
    // 0より大きければ、除く画素を`FillColor`で塗る。
    float Fill;
};

float4 convert(float4 color, float2 uv)
{
    float over = (luminance(color.rgb) - Threshold) * Direction - BRIGHT_EPSILON;
    clip(Fill > 0.0f ? 1.0f : -over);
    return over > 0.0f ? FillColor : color;
}
#endif

#ifdef BRIGHT_SCALE
cbuffer Constants : register(b0)
{
    float MinBright;
    // `MinBright`からの差に掛ける倍率。
    float Scale;
};

float4 convert(float4 color, float2 uv)
{
    float3 rgb = saturate(color.rgb);
    float before = lightness(rgb);
    float after = saturate((before - MinBright) * Scale);
    // 色の幅がない白と黒では、割られる値も0になる。
    float ratio = max_range(after) / max(max_range(before), 0.000001f);
    color.rgb = after + (rgb - before) * ratio;
    return color;
}
#endif

#if defined(HSB) || defined(HSB_ABSOLUTE)
cbuffer Constants : register(b0)
{
    // `HSB`ではXだけを使い、足す色相を、1周を1として表す。`HSB_ABSOLUTE`では、その色相の最も鮮やかな色。
    float3 Hue;
    // 彩度の倍率。
    float Saturation;
    // 明るさの倍率と、足す値。
    float BrightScale;
    float BrightAdd;
};

float4 convert(float4 color, float2 uv)
{
    float3 rgb = saturate(color.rgb * BrightScale + BrightAdd);
    float high = max(rgb.r, max(rgb.g, rgb.b));
    float low = min(rgb.r, min(rgb.g, rgb.b));
    float range = high - low;
    float bright = (high + low) * 0.5f;
#ifdef HSB
    float safe_range = max(range, 0.000001f);
    // 1周を6とする色相。
    float hue = rgb.r == high ? (rgb.g - rgb.b) / safe_range
        : rgb.g == high ? (rgb.b - rgb.r) / safe_range + 2.0f
        : (rgb.r - rgb.g) / safe_range + 4.0f;
    float3 position = frac(hue / 6.0f + Hue.x + float3(1.0f, 2.0f / 3.0f, 1.0f / 3.0f));
    float3 pure = saturate(abs(position * 6.0f - 3.0f) - 1.0f);
#else
    float3 pure = Hue;
#endif
    // 彩度が1を超えないように、その明度での最大の幅で止める。
    color.rgb = bright + (pure - 0.5f) * min(range * Saturation, max_range(bright));
    return color;
}
#endif

#ifdef INVERT
float4 convert(float4 color, float2 uv)
{
    color.rgb = 1.0f - color.rgb;
    return color;
}
#endif

#ifdef LEVEL
cbuffer Constants : register(b0)
{
    float Min;
    // `Min`からの差に掛ける倍率。
    float Scale;
    // ガンマ値の逆数。
    float Power;
    float AfterMin;
    // `AfterMin`から、変換後の最大値までの差。
    float AfterRange;
};

float4 convert(float4 color, float2 uv)
{
    color.rgb = AfterMin + pow(saturate((color.rgb - Min) * Scale), Power) * AfterRange;
    return color;
}
#endif

#ifdef TWO_COLOR
cbuffer Constants : register(b0)
{
    float4 LowColor;
    float4 HighColor;
    float Threshold;
};

float4 convert(float4 color, float2 uv)
{
    return luminance(color.rgb) - Threshold > BRIGHT_EPSILON ? HighColor : LowColor;
}
#endif

#ifdef GRADIENT_MAP
cbuffer Constants : register(b0)
{
    // マップの左上の画素の中心の、テクスチャの座標。
    float2 MapOrigin;
    // 右隣の画素までの、テクスチャの座標の差。
    float PixelWidth;
    // マップの幅。
    float Width;
    // 0より大きければ、マップを左右反転する。
    float Reverse;
};

float4 convert(float4 color, float2 uv)
{
    float bright = saturate(luminance(color.rgb));
    bright = Reverse > 0.0f ? 1.0f - bright : bright;
    float index = min(floor((bright + BRIGHT_EPSILON) * Width), Width - 1.0f);
    // 隣の画素との座標の差が大きくても、最も大きいミップマップを読む。
    float2 position = float2(MapOrigin.x + index * PixelWidth, MapOrigin.y);
    float4 mapped = SubGraph.SampleBias(GraphSampler, position, -16.0f);
#ifdef PREMUL_ALPHA
    mapped = divide_alpha(mapped);
#endif
    mapped.a *= color.a;
    return mapped;
}
#endif

#ifdef REPLACEMENT
cbuffer Constants : register(b0)
{
    float4 Target;
    float4 Next;
};

float4 convert(float4 color, float2 uv)
{
    float4 difference = abs(color - Target);
    float2 largest = max(difference.xy, difference.zw);
    return max(largest.x, largest.y) < 0.5f / 255.0f ? Next : color;
}
#endif

#ifdef MULTIPLY_ALPHA
float4 convert(float4 color, float2 uv)
{
    color.rgb *= color.a;
    return color;
}
#endif

#ifdef DIVIDE_ALPHA
float4 convert(float4 color, float2 uv)
{
    return divide_alpha(color);
}
#endif

#ifdef FLOAT_COLOR_SCALE
cbuffer Constants : register(b0)
{
    float4 PreSub;
    float4 Scale;
};

float4 convert(float4 color, float2 uv)
{
    return (color - PreSub) * Scale;
}
#endif

#if defined(YUV) || defined(YUV_SUB_GRAPH)
cbuffer Constants : register(b0)
{
    // `Graph`の座標を、`SubGraph`の座標に直す倍率と、足す値。
    float4 SubGraphTransform;
    // `SubGraph`の範囲の、右下の画素の中心の座標。
    float2 SubGraphMax;
    // アルファになる画素までの、`Graph`の座標の差。
    float AlphaOffset;
    // 0より大きければ、`AlphaOffset`だけ右の画素の赤をアルファにする。
    float RightAlpha;
};

float3 yuv_to_rgb(float3 yuv)
{
    float y = 1.164f * (yuv.x - 0.0625f);
    float2 chroma = yuv.yz - 0.5f;
    return saturate(float3(
        y + 1.596f * chroma.y,
        y - 0.391f * chroma.x - 0.813f * chroma.y,
        y + 2.018f * chroma.x));
}

float3 read_yuv(float2 uv)
{
    float3 yuv = Graph.Sample(GraphSampler, uv).rgb;
#ifdef YUV_SUB_GRAPH
    float2 position = min(uv * SubGraphTransform.xy + SubGraphTransform.zw, SubGraphMax);
    yuv.yz = SubGraph.Sample(GraphSampler, position).rg;
#endif
    return yuv;
}

float4 convert(float4 color, float2 uv)
{
    float3 rgb = yuv_to_rgb(read_yuv(uv));
    float alpha = yuv_to_rgb(read_yuv(uv + float2(AlphaOffset, 0.0f))).r;
    return float4(rgb, RightAlpha > 0.0f ? alpha : 1.0f);
}
#endif

float4 ps_main(Pixel input) : SV_Target
{
    float4 color = Graph.Sample(GraphSampler, input.uv);
#ifdef PREMUL_ALPHA
    color = divide_alpha(color);
#endif
    color = convert(color, input.uv);
#ifdef PREMUL_ALPHA
    color.rgb *= color.a;
#endif
    return color;
}
