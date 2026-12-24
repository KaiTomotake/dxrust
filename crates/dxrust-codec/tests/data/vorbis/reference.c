/*
 * Ogg Vorbisの試験データを作る。使い方はREADME.mdにある。
 *
 *   reference encode <出力先>     計算で作った音を、公式の符号化器でOgg Vorbisにする
 *   reference decode <a.ogg>...   公式のライブラリで復号し、a.f32に書く
 */
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <vorbis/vorbisenc.h>
#include <vorbis/vorbisfile.h>

static void write_page(FILE *file, const ogg_page *page)
{
    fwrite(page->header, 1, page->header_len, file);
    fwrite(page->body, 1, page->body_len, file);
}

/* チャンネルごとに周波数の異なる正弦波。2048サンプルごとに、短い雑音を重ねる。 */
static float signal(long time, int channel, long rate, uint32_t *random)
{
    double angle = 2.0 * 3.14159265358979 * (220.0 * (channel + 1)) * time / rate;
    *random = *random * 1664525u + 1013904223u;
    double noise = (int32_t)*random / 2147483648.0;
    return (float)(0.4 * sin(angle) + (time % 2048 < 64 ? 0.5 : 0.01) * noise);
}

static void encode(const char *directory, const char *name, int serial, int channels, long rate,
                   float quality, long samples)
{
    char path[1024];
    snprintf(path, sizeof path, "%s/%s.ogg", directory, name);
    FILE *file = fopen(path, "wb");
    vorbis_info info;
    vorbis_comment comment;
    vorbis_dsp_state dsp;
    vorbis_block block;
    ogg_stream_state stream;
    ogg_page page;
    ogg_packet packet, comment_packet, setup_packet;

    vorbis_info_init(&info);
    if (!file || vorbis_encode_init_vbr(&info, channels, rate, quality)) {
        fprintf(stderr, "%s\n", path);
        exit(1);
    }
    vorbis_comment_init(&comment);
    vorbis_comment_add_tag(&comment, "TITLE", "\xE8\xA9\xA6\xE9\xA8\x93"); /* 「試験」 */
    vorbis_comment_add_tag(&comment, "LOOPSTART", "1000");
    vorbis_comment_add_tag(&comment, "LOOPLENGTH", "2000");
    vorbis_analysis_init(&dsp, &info);
    vorbis_block_init(&dsp, &block);
    ogg_stream_init(&stream, serial);
    vorbis_analysis_headerout(&dsp, &comment, &packet, &comment_packet, &setup_packet);
    ogg_stream_packetin(&stream, &packet);
    ogg_stream_packetin(&stream, &comment_packet);
    ogg_stream_packetin(&stream, &setup_packet);
    while (ogg_stream_flush(&stream, &page))
        write_page(file, &page);

    uint32_t random = 1;
    long time = 0;
    for (int ended = 0; !ended;) {
        long count = samples - time < 1024 ? samples - time : 1024;
        if (count > 0) {
            float **buffer = vorbis_analysis_buffer(&dsp, count);
            for (long i = 0; i < count; i++)
                for (int c = 0; c < channels; c++)
                    buffer[c][i] = signal(time + i, c, rate, &random);
        }
        vorbis_analysis_wrote(&dsp, count);
        time += count;
        while (vorbis_analysis_blockout(&dsp, &block) == 1) {
            vorbis_analysis(&block, NULL);
            vorbis_bitrate_addblock(&block);
            while (vorbis_bitrate_flushpacket(&dsp, &packet)) {
                ogg_stream_packetin(&stream, &packet);
                /* 位置の移動を確かめられるように、小さなページに分ける。 */
                while (ogg_stream_flush_fill(&stream, &page, 512)) {
                    write_page(file, &page);
                    ended |= ogg_page_eos(&page);
                }
            }
        }
    }
    fclose(file);
}

static void decode(const char *path)
{
    OggVorbis_File file;
    if (strlen(path) < 4 || ov_fopen(path, &file)) {
        fprintf(stderr, "%s\n", path);
        exit(1);
    }
    char *output_path = strdup(path);
    strcpy(output_path + strlen(path) - 4, ".f32");
    FILE *output = fopen(output_path, "wb");
    int channels = ov_info(&file, -1)->channels;
    float **pcm;
    int link;
    long count;
    while ((count = ov_read_float(&file, &pcm, 4096, &link)) != 0)
        for (long i = 0; i < count; i++)
            for (int c = 0; c < channels; c++)
                fwrite(&pcm[c][i], sizeof(float), 1, output);
    fclose(output);
}

int main(int argc, char **argv)
{
    if (argc == 3 && !strcmp(argv[1], "encode")) {
        puts(vorbis_version_string());
        encode(argv[2], "mono", 1, 1, 44100, 0.1f, 10000);
        encode(argv[2], "stereo", 2, 2, 44100, 0.6f, 9000);
        encode(argv[2], "stereo_low", 3, 2, 44100, -0.1f, 5000);
        encode(argv[2], "surround", 4, 6, 48000, 0.3f, 3500);
        return 0;
    }
    if (argc > 2 && !strcmp(argv[1], "decode")) {
        for (int i = 2; i < argc; i++)
            decode(argv[i]);
        return 0;
    }
    return 1;
}
