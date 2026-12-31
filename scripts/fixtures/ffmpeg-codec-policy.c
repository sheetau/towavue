#include <libavcodec/avcodec.h>
#include <libavcodec/bsf.h>
#include <libavformat/avformat.h>
#include <libavutil/hwcontext.h>
#include <stdio.h>

#define CHECK(expr) do {                                      \
    if (!(expr)) {                                             \
        fprintf(stderr, "Codec policy failed: %s\n", #expr);   \
        return 1;                                              \
    }                                                          \
} while (0)

int main(void) {
    CHECK(!avcodec_find_encoder(AV_CODEC_ID_HEVC));
    CHECK(!avcodec_find_encoder(AV_CODEC_ID_VVC));
    CHECK(!avcodec_find_decoder(AV_CODEC_ID_VVC));
    CHECK(!avcodec_descriptor_get(AV_CODEC_ID_VVC));
    CHECK(!av_parser_init(AV_CODEC_ID_VVC));
    CHECK(!av_bsf_get_by_name("hevc_metadata"));
    CHECK(!av_bsf_get_by_name("vvc_metadata"));
    CHECK(!av_bsf_get_by_name("vvc_mp4toannexb"));
    CHECK(!av_find_input_format("vvc"));
    CHECK(!av_guess_format("vvc", NULL, NULL));
    CHECK(!av_guess_format("hevc", NULL, NULL));
    CHECK(av_guess_format("mpegts", NULL, NULL));
    CHECK(av_find_input_format("hevc"));
    CHECK(av_bsf_get_by_name("hevc_mp4toannexb"));
    CHECK(avcodec_find_encoder_by_name("h264_mf"));
    CHECK(!avcodec_find_encoder_by_name("libopenh264"));
    CHECK(!avcodec_find_decoder_by_name("libopenh264"));

    // Exercise the four exports used by the runtime on the staged library.
    CHECK(avcodec_towavue_preroll_v1_codecs() == 5);
    AVBufferRef *policy = avcodec_towavue_preroll_v1_alloc(1);
    CHECK(policy);
    AVFrame *frame = av_frame_alloc();
    CHECK(frame);
    CHECK(avcodec_towavue_preroll_v1_ack(frame) == 0);
    CHECK(avcodec_towavue_preroll_v1_stop(policy) == 0);
    av_frame_free(&frame);
    av_buffer_unref(&policy);

    // This checks registration. Device creation and actual D3D11VA playback
    // are covered separately by the Windows runtime tests.
    const enum AVCodecID ids[] = { AV_CODEC_ID_HEVC, AV_CODEC_ID_H264 };
    for (int i = 0; i < 2; i++) {
        const AVCodec *codec = avcodec_find_decoder(ids[i]);
        CHECK(codec);
        int d3d = 0;
        for (int j = 0; ; j++) {
            const AVCodecHWConfig *cfg = avcodec_get_hw_config(codec, j);
            if (!cfg)
                break;
            if (cfg->device_type == AV_HWDEVICE_TYPE_D3D11VA)
                d3d = 1;
        }
        CHECK(d3d);
        AVCodecParserContext *parser = av_parser_init(ids[i]);
        CHECK(parser);
        av_parser_close(parser);
    }

    const AVCodec *codec;
    void *iterator = NULL;
    while ((codec = av_codec_iterate(&iterator))) {
        CHECK(codec->id != AV_CODEC_ID_VVC);
        CHECK(codec->id != AV_CODEC_ID_HEVC || !av_codec_is_encoder(codec));
    }
    puts("Verified codec registrations, API lookup, filters and formats.");
    return 0;
}
