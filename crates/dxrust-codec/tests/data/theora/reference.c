/*
 * Ogg Theoraの試験データを作る。使い方はREADME.mdにある。
 *
 *   reference encode <出力先>     計算で作った画像を、公式の符号化器でOgg Theoraにする
 *   reference decode <a.ogv>...   公式のライブラリで復号し、a.yuvに書く
 */
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <theora/theoradec.h>
#include <theora/theoraenc.h>

static void check(int condition, const char *message)
{
    if (!condition) {
        fprintf(stderr, "%s\n", message);
        exit(1);
    }
}

static void write_page(FILE *file, const ogg_page *page)
{
    fwrite(page->header, 1, page->header_len, file);
    fwrite(page->body, 1, page->body_len, file);
}

/* なめらかな背景の上を、市松模様の四角と雑音が動く。 */
static unsigned char pixel(int plane, int x, int y, int frame, uint32_t *random)
{
    *random = *random * 1664525u + 1013904223u;
    int left = 5 + frame * 3, top = 4 + frame * 2;
    if (x >= left && x < left + 20 && y >= top && y < top + 16)
        return plane ? 60 + 100 * plane : ((x - left) / 4 + (y - top) / 4) % 2 ? 230 : 25;
    double value = 128 + 60 * sin((x + frame) * 0.09 + plane) + 40 * cos(y * 0.13 - plane);
    return (unsigned char)(value + (*random >> 29));
}

struct settings {
    const char *name;
    int width, height, x, y;
    th_pixel_fmt format;
    int quality, frames, key_interval;
};

static void encode(const char *directory, const struct settings *settings, int serial)
{
    char path[1024];
    snprintf(path, sizeof path, "%s/%s.ogv", directory, settings->name);
    FILE *file = fopen(path, "wb");
    check(file != NULL, path);

    th_info info;
    th_info_init(&info);
    info.pic_width = settings->width;
    info.pic_height = settings->height;
    info.pic_x = settings->x;
    info.pic_y = settings->y;
    info.frame_width = (settings->width + settings->x + 15) & ~15;
    info.frame_height = (settings->height + settings->y + 15) & ~15;
    info.fps_numerator = 30000;
    info.fps_denominator = 1001;
    info.pixel_fmt = settings->format;
    info.quality = settings->quality;
    info.keyframe_granule_shift = 6;
    th_enc_ctx *encoder = th_encode_alloc(&info);
    check(encoder != NULL, "th_encode_alloc");
    ogg_uint32_t interval = settings->key_interval;
    th_encode_ctl(encoder, TH_ENCCTL_SET_KEYFRAME_FREQUENCY_FORCE, &interval, sizeof interval);

    ogg_stream_state stream;
    ogg_packet packet;
    ogg_page page;
    ogg_stream_init(&stream, serial);
    th_comment comment;
    th_comment_init(&comment);
    for (int index = 0; th_encode_flushheader(encoder, &comment, &packet) > 0; index++) {
        ogg_stream_packetin(&stream, &packet);
        if (index == 0)
            while (ogg_stream_flush(&stream, &page))
                write_page(file, &page);
    }
    while (ogg_stream_flush(&stream, &page))
        write_page(file, &page);

    int halves_x = !(settings->format & 1), halves_y = !(settings->format & 2);
    uint32_t random = 1;
    for (int frame = 0; frame < settings->frames; frame++) {
        th_ycbcr_buffer image;
        for (int plane = 0; plane < 3; plane++) {
            int width = info.frame_width >> (plane && halves_x);
            int height = info.frame_height >> (plane && halves_y);
            image[plane].width = image[plane].stride = width;
            image[plane].height = height;
            image[plane].data = malloc(width * height);
            for (int y = 0; y < height; y++)
                for (int x = 0; x < width; x++)
                    image[plane].data[y * width + x] =
                        pixel(plane, x << (plane && halves_x), y << (plane && halves_y),
                              frame, &random);
        }
        check(th_encode_ycbcr_in(encoder, image) == 0, "th_encode_ycbcr_in");
        while (th_encode_packetout(encoder, frame + 1 == settings->frames, &packet) > 0)
            ogg_stream_packetin(&stream, &packet);
        /* 位置の移動を確かめられるように、小さなページに分ける。 */
        while (frame % 3 == 2 || frame + 1 == settings->frames
                   ? ogg_stream_flush(&stream, &page)
                   : ogg_stream_pageout(&stream, &page))
            write_page(file, &page);
        for (int plane = 0; plane < 3; plane++)
            free(image[plane].data);
    }
    fclose(file);
}

/* 表示する範囲を、上の行から書く。 */
static void write_image(FILE *output, const th_info *info, th_ycbcr_buffer image)
{
    for (int plane = 0; plane < 3; plane++) {
        int shift_x = plane && !(info->pixel_fmt & 1);
        int shift_y = plane && !(info->pixel_fmt & 2);
        int left = info->pic_x >> shift_x, top = info->pic_y >> shift_y;
        int right = (info->pic_x + info->pic_width - 1) >> shift_x;
        int bottom = (info->pic_y + info->pic_height - 1) >> shift_y;
        for (int y = top; y <= bottom; y++)
            fwrite(image[plane].data + y * image[plane].stride + left, 1, right - left + 1,
                   output);
    }
}

static void decode(const char *path)
{
    size_t length = strlen(path);
    FILE *input = fopen(path, "rb");
    check(input != NULL && length > 4, path);
    char *output_path = strdup(path);
    strcpy(output_path + length - 4, ".yuv");
    FILE *output = fopen(output_path, "wb");

    ogg_sync_state sync;
    ogg_stream_state stream;
    ogg_page page;
    ogg_packet packet;
    th_info info;
    th_comment comment;
    th_setup_info *setup = NULL;
    th_dec_ctx *decoder = NULL;
    int has_stream = 0;
    ogg_sync_init(&sync);
    th_info_init(&info);
    th_comment_init(&comment);
    for (;;) {
        while (ogg_sync_pageout(&sync, &page) == 1) {
            if (!has_stream) {
                ogg_stream_init(&stream, ogg_page_serialno(&page));
                has_stream = 1;
            }
            ogg_stream_pagein(&stream, &page);
            while (ogg_stream_packetout(&stream, &packet) == 1) {
                if (!decoder) {
                    int result = th_decode_headerin(&info, &comment, &setup, &packet);
                    check(result >= 0, path);
                    if (result > 0)
                        continue;
                    decoder = th_decode_alloc(&info, setup);
                    check(decoder != NULL, "th_decode_alloc");
                }
                th_ycbcr_buffer image;
                th_decode_packetin(decoder, &packet, NULL);
                th_decode_ycbcr_out(decoder, image);
                write_image(output, &info, image);
            }
        }
        char *buffer = ogg_sync_buffer(&sync, 65536);
        size_t count = fread(buffer, 1, 65536, input);
        if (count == 0)
            break;
        ogg_sync_wrote(&sync, count);
    }
    fclose(input);
    fclose(output);
}

int main(int argc, char **argv)
{
    static const struct settings all[] = {
        {"yuv420", 64, 48, 0, 0, TH_PF_420, 40, 10, 4},
        {"yuv422", 48, 64, 0, 0, TH_PF_422, 30, 6, 64},
        {"yuv444", 48, 32, 0, 0, TH_PF_444, 50, 6, 64},
        {"cropped", 45, 38, 7, 5, TH_PF_420, 20, 8, 64},
    };
    if (argc == 3 && !strcmp(argv[1], "encode")) {
        puts(th_version_string());
        for (size_t i = 0; i < sizeof all / sizeof *all; i++)
            encode(argv[2], &all[i], (int)i + 1);
        return 0;
    }
    if (argc > 2 && !strcmp(argv[1], "decode")) {
        for (int i = 2; i < argc; i++)
            decode(argv[i]);
        return 0;
    }
    return 1;
}
