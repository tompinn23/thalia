/*
 * Probe NIF: opens a media file with libavformat and returns what FFmpeg knows about it as plain
 * terms, using FFmpeg's own field names and values. Nothing is interpreted here (no defaults, no
 * classification); Elixir does that. Unknown or unset values that are C sentinels
 * (AV_NOPTS_VALUE, NULL strings) become nil; everything else is passed through as FFmpeg has it.
 */
#include <stdarg.h>
#include <stddef.h>
#include <string.h>

#include <erl_nif.h>
#include "libavcodec/avcodec.h"
#include "libavformat/avformat.h"
#include "libavutil/channel_layout.h"
#include "libavutil/dovi_meta.h"
#include "libavutil/log.h"
#include "libavutil/mastering_display_metadata.h"
#include "libavutil/pixdesc.h"

#define MAX_KEYS 48

static ERL_NIF_TERM atom_ok;
static ERL_NIF_TERM atom_error;
static ERL_NIF_TERM atom_nil;
static ERL_NIF_TERM atom_true;
static ERL_NIF_TERM atom_false;
static ERL_NIF_TERM atom_open_failed;
static ERL_NIF_TERM atom_no_stream_info;


#define LOG_LIMIT (64 * 1024)
#define LOG_TRUNCATED "[log truncated]\n"

struct tls_log {
    ErlNifBinary logbuf;
    size_t used;
    int print_prefix;
    int truncated;
};

static _Thread_local struct tls_log *logger;

/* --- term helpers ---------------------------------------------------------------------------- */

/* Keys and values collected for one map. Keys are atoms made from literals. */
typedef struct {
    ERL_NIF_TERM keys[MAX_KEYS];
    ERL_NIF_TERM values[MAX_KEYS];
    unsigned count;
} MapBuilder;

static void put(ErlNifEnv *env, MapBuilder *map, const char *key, ERL_NIF_TERM value) {
    map->keys[map->count] = enif_make_atom(env, key);
    map->values[map->count] = value;
    map->count++;
}

static ERL_NIF_TERM make_map(ErlNifEnv *env, MapBuilder *map) {
    ERL_NIF_TERM result;
    /* Only fails on duplicate keys, which the fixed key lists here can't have. */
    enif_make_map_from_arrays(env, map->keys, map->values, map->count, &result);
    return result;
}

/* A binary copy of a C string, or nil for NULL. */
static ERL_NIF_TERM make_string(ErlNifEnv *env, const char *string) {
    ERL_NIF_TERM term;
    size_t length;

    if(string == NULL) {
        return atom_nil;
    }
    length = strlen(string);
    memcpy(enif_make_new_binary(env, length, &term), string, length);
    return term;
}

static ERL_NIF_TERM make_timestamp(ErlNifEnv *env, int64_t value) {
    return value == AV_NOPTS_VALUE ? atom_nil : enif_make_int64(env, value);
}

static ERL_NIF_TERM make_rational(ErlNifEnv *env, AVRational value) {
    return enif_make_tuple2(env, enif_make_int(env, value.num), enif_make_int(env, value.den));
}

static ERL_NIF_TERM make_bool(int value) {
    return value ? atom_true : atom_false;
}

/* %{"key" => "value"}; a repeated key keeps its last value. */
static ERL_NIF_TERM make_dict(ErlNifEnv *env, const AVDictionary *dict) {
    ERL_NIF_TERM map = enif_make_new_map(env);
    const AVDictionaryEntry *entry = NULL;

    while((entry = av_dict_iterate(dict, entry))) {
        enif_make_map_put(env, map, make_string(env, entry->key), make_string(env, entry->value), &map);
    }
    return map;
}

static ERL_NIF_TERM take_log(ErlNifEnv *env, struct tls_log *log) {
    logger = NULL;
    if(!enif_realloc_binary(&log->logbuf, log->used)) {
        enif_release_binary(&log->logbuf);
        return enif_raise_exception(env, enif_make_atom(env, "enomem"));
    }
    return enif_make_binary(env, &log->logbuf);
}

/* {:error, {reason, "FFmpeg's message for averror"}} */
static ERL_NIF_TERM make_av_error(ErlNifEnv *env, ERL_NIF_TERM reason, int averror, ERL_NIF_TERM log) {
    char message[AV_ERROR_MAX_STRING_SIZE];

    av_strerror(averror, message, sizeof(message));
    return enif_make_tuple2(env, atom_error, enif_make_tuple3(env, reason, make_string(env, message), log));
}

/* --- format ---------------------------------------------------------------------------------- */

static ERL_NIF_TERM make_format(ErlNifEnv *env, const AVFormatContext *ctx) {
    MapBuilder map = {0};

    put(env, &map, "name", make_string(env, ctx->iformat->name));
    put(env, &map, "long_name", make_string(env, ctx->iformat->long_name));
    /* In AV_TIME_BASE units (microseconds). */
    put(env, &map, "start_time", make_timestamp(env, ctx->start_time));
    put(env, &map, "duration", make_timestamp(env, ctx->duration));
    put(env, &map, "bit_rate", enif_make_int64(env, ctx->bit_rate));
    put(env, &map, "probe_score", enif_make_int(env, ctx->probe_score));
    put(env, &map, "metadata", make_dict(env, ctx->metadata));
    return make_map(env, &map);
}

/* --- side data ------------------------------------------------------------------------------- */

static const void *side_data(const AVCodecParameters *par, enum AVPacketSideDataType type, size_t min_size) {
    const AVPacketSideData *sd = av_packet_side_data_get(par->coded_side_data, par->nb_coded_side_data, type);
    return sd != NULL && sd->size >= min_size ? sd->data : NULL;
}

static ERL_NIF_TERM make_chromaticity(ErlNifEnv *env, const AVRational xy[2]) {
    return enif_make_tuple2(env, make_rational(env, xy[0]), make_rational(env, xy[1]));
}

static ERL_NIF_TERM make_side_data(ErlNifEnv *env, const AVCodecParameters *par) {
    MapBuilder map = {0};
    const AVMasteringDisplayMetadata *md;
    const AVContentLightMetadata *cll;
    const AVDOVIDecoderConfigurationRecord *dovi;

    md = side_data(par, AV_PKT_DATA_MASTERING_DISPLAY_METADATA, sizeof(*md));
    if(md != NULL) {
        MapBuilder m = {0};
        put(env, &m, "has_primaries", make_bool(md->has_primaries));
        put(env, &m, "has_luminance", make_bool(md->has_luminance));
        /* display_primaries is r, g, b; each is {x, y}. */
        put(env, &m, "display_primaries", enif_make_tuple3(env,
            make_chromaticity(env, md->display_primaries[0]),
            make_chromaticity(env, md->display_primaries[1]),
            make_chromaticity(env, md->display_primaries[2])));
        put(env, &m, "white_point", make_chromaticity(env, md->white_point));
        put(env, &m, "min_luminance", make_rational(env, md->min_luminance));
        put(env, &m, "max_luminance", make_rational(env, md->max_luminance));
        put(env, &map, "mastering_display", make_map(env, &m));
    }

    cll = side_data(par, AV_PKT_DATA_CONTENT_LIGHT_LEVEL, sizeof(*cll));
    if(cll != NULL) {
        MapBuilder m = {0};
        put(env, &m, "max_cll", enif_make_uint(env, cll->MaxCLL));
        put(env, &m, "max_fall", enif_make_uint(env, cll->MaxFALL));
        put(env, &map, "content_light_level", make_map(env, &m));
    }

    /* Older muxers write a record without the trailing fields: require up to the last one read. */
    dovi = side_data(par, AV_PKT_DATA_DOVI_CONF,
                     offsetof(AVDOVIDecoderConfigurationRecord, dv_bl_signal_compatibility_id) + 1);
    if(dovi != NULL) {
        MapBuilder m = {0};
        put(env, &m, "dv_version_major", enif_make_uint(env, dovi->dv_version_major));
        put(env, &m, "dv_version_minor", enif_make_uint(env, dovi->dv_version_minor));
        put(env, &m, "dv_profile", enif_make_uint(env, dovi->dv_profile));
        put(env, &m, "dv_level", enif_make_uint(env, dovi->dv_level));
        put(env, &m, "rpu_present_flag", make_bool(dovi->rpu_present_flag));
        put(env, &m, "el_present_flag", make_bool(dovi->el_present_flag));
        put(env, &m, "bl_present_flag", make_bool(dovi->bl_present_flag));
        put(env, &m, "dv_bl_signal_compatibility_id", enif_make_uint(env, dovi->dv_bl_signal_compatibility_id));
        put(env, &map, "dovi", make_map(env, &m));
    }

    return make_map(env, &map);
}

/* --- streams --------------------------------------------------------------------------------- */

static ERL_NIF_TERM make_media_type(ErlNifEnv *env, enum AVMediaType type) {
    const char *name = av_get_media_type_string(type);
    return enif_make_atom(env, name != NULL ? name : "unknown");
}

static ERL_NIF_TERM make_field_order(ErlNifEnv *env, enum AVFieldOrder order) {
    /* The names ffprobe prints; FFmpeg has no function for these. */
    switch(order) {
        case AV_FIELD_PROGRESSIVE: return enif_make_atom(env, "progressive");
        case AV_FIELD_TT: return enif_make_atom(env, "tt");
        case AV_FIELD_BB: return enif_make_atom(env, "bb");
        case AV_FIELD_TB: return enif_make_atom(env, "tb");
        case AV_FIELD_BT: return enif_make_atom(env, "bt");
        default: return atom_nil;
    }
}

/* The names of the AV_DISPOSITION_* bits set in flags, as atoms ("default" -> :default). */
static ERL_NIF_TERM make_disposition(ErlNifEnv *env, int flags) {
    ERL_NIF_TERM list = enif_make_list(env, 0);
    int bit;

    for(bit = 31; bit >= 0; bit--) {
        int flag = (int)(1u << bit);
        const char *name;
        if(!(flags & flag)) {
            continue;
        }
        name = av_disposition_to_string(flag);
        list = enif_make_list_cell(env, name != NULL ? enif_make_atom(env, name) : enif_make_int(env, flag), list);
    }
    return list;
}

static void put_video(ErlNifEnv *env, MapBuilder *map, const AVStream *st, const AVCodecParameters *par) {
    put(env, map, "width", enif_make_int(env, par->width));
    put(env, map, "height", enif_make_int(env, par->height));
    const AVPixFmtDescriptor *pix_desc = av_pix_fmt_desc_get(par->format);

    put(env, map, "pix_fmt", make_string(env, av_get_pix_fmt_name(par->format)));
    /* Bits of the first (luma) component; nil when the pixel format is unknown. */
    put(env, map, "pix_fmt_depth", pix_desc != NULL ? enif_make_int(env, pix_desc->comp[0].depth) : atom_nil);
    put(env, map, "level", enif_make_int(env, par->level));
    /* The container's and the codec's; Elixir picks (the container's wins when set). */
    put(env, map, "sample_aspect_ratio", make_rational(env, st->sample_aspect_ratio));
    put(env, map, "codec_sample_aspect_ratio", make_rational(env, par->sample_aspect_ratio));
    put(env, map, "avg_frame_rate", make_rational(env, st->avg_frame_rate));
    put(env, map, "r_frame_rate", make_rational(env, st->r_frame_rate));
    put(env, map, "field_order", make_field_order(env, par->field_order));
    put(env, map, "color_range", make_string(env, av_color_range_name(par->color_range)));
    put(env, map, "color_space", make_string(env, av_color_space_name(par->color_space)));
    put(env, map, "color_trc", make_string(env, av_color_transfer_name(par->color_trc)));
    put(env, map, "color_primaries", make_string(env, av_color_primaries_name(par->color_primaries)));
    put(env, map, "chroma_location", make_string(env, av_chroma_location_name(par->chroma_location)));
    put(env, map, "bits_per_raw_sample", enif_make_int(env, par->bits_per_raw_sample));
}

static void put_audio(ErlNifEnv *env, MapBuilder *map, const AVCodecParameters *par) {
    char layout[128];
    int ret = av_channel_layout_describe(&par->ch_layout, layout, sizeof(layout));

    put(env, map, "sample_rate", enif_make_int(env, par->sample_rate));
    put(env, map, "channels", enif_make_int(env, par->ch_layout.nb_channels));
    put(env, map, "channel_layout", ret > 0 ? make_string(env, layout) : atom_nil);
    put(env, map, "sample_fmt", make_string(env, av_get_sample_fmt_name(par->format)));
    put(env, map, "bits_per_raw_sample", enif_make_int(env, par->bits_per_raw_sample));
}

static ERL_NIF_TERM make_stream(ErlNifEnv *env, const AVStream *st) {
    const AVCodecParameters *par = st->codecpar;
    const AVCodecDescriptor *descriptor = avcodec_descriptor_get(par->codec_id);
    char fourcc[AV_FOURCC_MAX_STRING_SIZE];
    MapBuilder map = {0};

    put(env, &map, "index", enif_make_int(env, st->index));
    put(env, &map, "id", enif_make_int(env, st->id));
    put(env, &map, "type", make_media_type(env, par->codec_type));
    put(env, &map, "codec", make_string(env, avcodec_get_name(par->codec_id)));
    put(env, &map, "codec_long_name", descriptor != NULL ? make_string(env, descriptor->long_name) : atom_nil);
    /* NULL for AV_PROFILE_UNKNOWN or a profile FFmpeg has no name for. */
    put(env, &map, "profile", make_string(env, avcodec_profile_name(par->codec_id, par->profile)));
    put(env, &map, "codec_tag", make_string(env, av_fourcc_make_string(fourcc, par->codec_tag)));
    put(env, &map, "bit_rate", enif_make_int64(env, par->bit_rate));
    put(env, &map, "time_base", make_rational(env, st->time_base));
    put(env, &map, "start_time", make_timestamp(env, st->start_time));
    put(env, &map, "duration", make_timestamp(env, st->duration));
    put(env, &map, "nb_frames", enif_make_int64(env, st->nb_frames));
    put(env, &map, "disposition", make_disposition(env, st->disposition));
    put(env, &map, "metadata", make_dict(env, st->metadata));
    put(env, &map, "side_data", make_side_data(env, par));

    if(par->codec_type == AVMEDIA_TYPE_VIDEO) {
        put_video(env, &map, st, par);
    } else if(par->codec_type == AVMEDIA_TYPE_AUDIO) {
        put_audio(env, &map, par);
    }
    return make_map(env, &map);
}

static ERL_NIF_TERM make_streams(ErlNifEnv *env, const AVFormatContext *ctx) {
    ERL_NIF_TERM list = enif_make_list(env, 0);
    unsigned i = ctx->nb_streams;

    while(i-- > 0) {
        list = enif_make_list_cell(env, make_stream(env, ctx->streams[i]), list);
    }
    return list;
}

/* --- chapters -------------------------------------------------------------------------------- */

static ERL_NIF_TERM make_chapters(ErlNifEnv *env, const AVFormatContext *ctx) {
    ERL_NIF_TERM list = enif_make_list(env, 0);
    unsigned i = ctx->nb_chapters;

    while(i-- > 0) {
        const AVChapter *ch = ctx->chapters[i];
        MapBuilder map = {0};
        put(env, &map, "id", enif_make_int64(env, ch->id));
        put(env, &map, "time_base", make_rational(env, ch->time_base));
        put(env, &map, "start", enif_make_int64(env, ch->start));
        put(env, &map, "end", enif_make_int64(env, ch->end));
        put(env, &map, "metadata", make_dict(env, ch->metadata));
        list = enif_make_list_cell(env, make_map(env, &map), list);
    }
    return list;
}



/* --- NIFs ------------------------------------------------------------------------------------ */

static ERL_NIF_TERM avcodec_version_nif(ErlNifEnv *env, int argc, const ERL_NIF_TERM argv[]) {
    return enif_make_uint(env, avcodec_version());
}

/*
 * probe(path) -> {:ok, %{format: map, streams: [map], chapters: [map], log: binary}}
 *              | {:error, {:open_failed | :no_stream_info, message, log}}
 * Every term is built before the file is closed: FFmpeg frees its strings with the context.
 */
static ERL_NIF_TERM probe_nif(ErlNifEnv *env, int argc, const ERL_NIF_TERM argv[]) {
    ErlNifBinary path;
    AVFormatContext *ctx = NULL;
    char pathbuf[4096];
    MapBuilder result = {0};
    int ret;

    if(!enif_inspect_binary(env, argv[0], &path)) {
        return enif_make_badarg(env);
    }
    if(path.size >= sizeof(pathbuf) || memchr(path.data, '\0', path.size) != NULL) {
        return enif_make_badarg(env);
    }
    memcpy(pathbuf, path.data, path.size);
    pathbuf[path.size] = '\0';

    struct tls_log log = {.used = 0, .print_prefix = 1, .truncated = 0};
    if(!enif_alloc_binary(LOG_LIMIT + sizeof LOG_TRUNCATED - 1, &log.logbuf)) {
        return enif_raise_exception(env, enif_make_atom(env, "enomem"));
    }
    logger = &log;

    ret = avformat_open_input(&ctx, pathbuf, NULL, NULL);
    if(ret < 0) {
        /* FFmpeg frees the context and sets it to NULL on failure */
        return make_av_error(env, atom_open_failed, ret, take_log(env, &log));
    }

    ret = avformat_find_stream_info(ctx, NULL);
    if(ret < 0) {
        avformat_close_input(&ctx);
        return make_av_error(env, atom_no_stream_info, ret, take_log(env, &log));
    }

    put(env, &result, "format", make_format(env, ctx));
    put(env, &result, "streams", make_streams(env, ctx));
    put(env, &result, "chapters", make_chapters(env, ctx));
    avformat_close_input(&ctx);
    put(env, &result, "log", take_log(env, &log));

    return enif_make_tuple2(env, atom_ok, make_map(env, &result));
}

/*
 * keyframes(path, stream_index) -> {:ok, %{time_base: {num, den}, start_time: int | nil,
 *                                         duration: int | nil, pts: [int], log: binary}}
 *                                | {:error, {:open_failed | :no_stream_info | :read_failed, message, log}}
 * The stream's keyframe packets' presentation timestamps (in time_base), in file order; packets
 * without one are left out. Every other stream is discarded, and the stream's own non-keyframes
 * too, so demuxers that can skip their data do. start_time and duration are the format's, in
 * AV_TIME_BASE units. Raises badarg for a stream index the file doesn't have.
 */
static ERL_NIF_TERM keyframes_nif(ErlNifEnv *env, int argc, const ERL_NIF_TERM argv[]) {
    ErlNifBinary path;
    AVFormatContext *ctx = NULL;
    AVPacket *packet = NULL;
    char pathbuf[4096];
    int index;
    int ret;
    int64_t *pts = NULL;
    size_t count = 0, capacity = 0;

    if(!enif_inspect_binary(env, argv[0], &path) || !enif_get_int(env, argv[1], &index)) {
        return enif_make_badarg(env);
    }
    if(path.size >= sizeof(pathbuf) || memchr(path.data, '\0', path.size) != NULL) {
        return enif_make_badarg(env);
    }
    memcpy(pathbuf, path.data, path.size);
    pathbuf[path.size] = '\0';

    struct tls_log log = {.used = 0, .print_prefix = 1, .truncated = 0};
    if(!enif_alloc_binary(LOG_LIMIT + sizeof LOG_TRUNCATED - 1, &log.logbuf)) {
        return enif_raise_exception(env, enif_make_atom(env, "enomem"));
    }
    logger = &log;

    ret = avformat_open_input(&ctx, pathbuf, NULL, NULL);
    if(ret < 0) {
        return make_av_error(env, atom_open_failed, ret, take_log(env, &log));
    }
    ret = avformat_find_stream_info(ctx, NULL);
    if(ret < 0) {
        avformat_close_input(&ctx);
        return make_av_error(env, atom_no_stream_info, ret, take_log(env, &log));
    }
    if(index < 0 || (unsigned)index >= ctx->nb_streams) {
        avformat_close_input(&ctx);
        take_log(env, &log);
        return enif_make_badarg(env);
    }
    for(unsigned i = 0; i < ctx->nb_streams; i++) {
        ctx->streams[i]->discard = (int)i == index ? AVDISCARD_NONKEY : AVDISCARD_ALL;
    }

    packet = av_packet_alloc();
    if(packet == NULL) {
        avformat_close_input(&ctx);
        take_log(env, &log);
        return enif_raise_exception(env, enif_make_atom(env, "enomem"));
    }
    while((ret = av_read_frame(ctx, packet)) >= 0) {
        if(packet->stream_index == index && (packet->flags & AV_PKT_FLAG_KEY) && packet->pts != AV_NOPTS_VALUE) {
            if(count == capacity) {
                capacity = capacity == 0 ? 1024 : capacity * 2;
                int64_t *grown = enif_realloc(pts, capacity * sizeof *pts);
                if(grown == NULL) {
                    enif_free(pts);
                    av_packet_free(&packet);
                    avformat_close_input(&ctx);
                    take_log(env, &log);
                    return enif_raise_exception(env, enif_make_atom(env, "enomem"));
                }
                pts = grown;
            }
            pts[count++] = packet->pts;
        }
        av_packet_unref(packet);
    }
    av_packet_free(&packet);
    if(ret != AVERROR_EOF) {
        enif_free(pts);
        avformat_close_input(&ctx);
        return make_av_error(env, enif_make_atom(env, "read_failed"), ret, take_log(env, &log));
    }

    /* Built from the end, so the list comes out in file order without reversing it. */
    ERL_NIF_TERM list = enif_make_list(env, 0);
    for(size_t i = count; i > 0; i--) {
        list = enif_make_list_cell(env, enif_make_int64(env, pts[i - 1]), list);
    }
    enif_free(pts);

    MapBuilder result = {0};
    put(env, &result, "time_base", make_rational(env, ctx->streams[index]->time_base));
    put(env, &result, "start_time", make_timestamp(env, ctx->start_time));
    put(env, &result, "duration", make_timestamp(env, ctx->duration));
    put(env, &result, "pts", list);
    avformat_close_input(&ctx);
    put(env, &result, "log", take_log(env, &log));
    return enif_make_tuple2(env, atom_ok, make_map(env, &result));
}

/*
 * index_keyframes(path, stream_index) -> {:ok, %{time_base: {num, den}, start_time: int | nil,
 *                                               duration: int | nil, pts: [int], log: binary}}
 *                                      | {:error, {:open_failed | :no_stream_info | :no_index, message, log}}
 * As keyframes/2, but from the container's index instead of its packets: Matroska's Cues, whose
 * times are presentation times. Reads only the headers, the Cues and the first cluster (for the
 * start time). :no_index for any other container, and for a Matroska file whose Cues don't list
 * the stream. Only for a file with Cues (Thalia.Probe.Matroska): without them the seek that
 * loads them falls back to reading packets, which can go through the whole file.
 */
static ERL_NIF_TERM index_keyframes_nif(ErlNifEnv *env, int argc, const ERL_NIF_TERM argv[]) {
    ErlNifBinary path;
    AVFormatContext *ctx = NULL;
    char pathbuf[4096];
    int index;
    int ret;

    if(!enif_inspect_binary(env, argv[0], &path) || !enif_get_int(env, argv[1], &index)) {
        return enif_make_badarg(env);
    }
    if(path.size >= sizeof(pathbuf) || memchr(path.data, '\0', path.size) != NULL) {
        return enif_make_badarg(env);
    }
    memcpy(pathbuf, path.data, path.size);
    pathbuf[path.size] = '\0';

    struct tls_log log = {.used = 0, .print_prefix = 1, .truncated = 0};
    if(!enif_alloc_binary(LOG_LIMIT + sizeof LOG_TRUNCATED - 1, &log.logbuf)) {
        return enif_raise_exception(env, enif_make_atom(env, "enomem"));
    }
    logger = &log;

    ret = avformat_open_input(&ctx, pathbuf, NULL, NULL);
    if(ret < 0) {
        return make_av_error(env, atom_open_failed, ret, take_log(env, &log));
    }
    if(index < 0 || (unsigned)index >= ctx->nb_streams) {
        avformat_close_input(&ctx);
        take_log(env, &log);
        return enif_make_badarg(env);
    }
    if(strcmp(ctx->iformat->name, "matroska,webm") != 0) {
        avformat_close_input(&ctx);
        return enif_make_tuple2(env, atom_error,
            enif_make_tuple3(env, enif_make_atom(env, "no_index"),
                             make_string(env, "only Matroska's Cues are read"), take_log(env, &log)));
    }

    /* The demuxer parses the Cues on the first seek. Nothing has read a packet yet, so every
       entry is a Cue. */
    AVStream *st = ctx->streams[index];
    av_seek_frame(ctx, index, 0, AVSEEK_FLAG_BACKWARD);
    int count = avformat_index_get_entries_count(st);
    if(count < 2) {
        avformat_close_input(&ctx);
        return enif_make_tuple2(env, atom_error,
            enif_make_tuple3(env, enif_make_atom(env, "no_index"),
                             make_string(env, "the Cues don't list this stream"), take_log(env, &log)));
    }

    /* Built from the end, so the list comes out in index (time) order. Before the stream info
       is found, as that reads packets and adds their keyframes to the index. */
    ERL_NIF_TERM list = enif_make_list(env, 0);
    for(int i = count; i > 0; i--) {
        const AVIndexEntry *entry = avformat_index_get_entry(st, i - 1);
        if(entry->flags & AVINDEX_KEYFRAME) {
            list = enif_make_list_cell(env, enif_make_int64(env, entry->timestamp), list);
        }
    }

    /* For the start time, which keyframes/2 measures from too. */
    ret = avformat_find_stream_info(ctx, NULL);
    if(ret < 0) {
        avformat_close_input(&ctx);
        return make_av_error(env, atom_no_stream_info, ret, take_log(env, &log));
    }

    MapBuilder result = {0};
    put(env, &result, "time_base", make_rational(env, st->time_base));
    put(env, &result, "start_time", make_timestamp(env, ctx->start_time));
    put(env, &result, "duration", make_timestamp(env, ctx->duration));
    put(env, &result, "pts", list);
    avformat_close_input(&ctx);
    put(env, &result, "log", take_log(env, &log));
    return enif_make_tuple2(env, atom_ok, make_map(env, &result));
}

/* How far first_packet/2 reads past where the seek landed before giving up on the stream. */
#define FIRST_PACKET_READ_LIMIT (64 * 1024 * 1024)

/*
 * first_packet(path, stream_index) -> {:ok, %{data: binary, log: binary}}
 *                                   | {:error, {:open_failed | :no_index | :no_packet | :read_failed, message, log}}
 * The data of the stream's first packet, found through Matroska's Cues: the first seek loads
 * them, and seeking forward to time 0 with the stream's own entries lands at its first one.
 * Every other stream is discarded. :no_index for any other container and when the Cues don't
 * list the stream; :no_packet when none of the stream's turns up within
 * FIRST_PACKET_READ_LIMIT bytes of there. Only for a file with Cues (Thalia.Probe.Matroska),
 * as index_keyframes/2.
 */
static ERL_NIF_TERM first_packet_nif(ErlNifEnv *env, int argc, const ERL_NIF_TERM argv[]) {
    ErlNifBinary path;
    AVFormatContext *ctx = NULL;
    AVPacket *packet = NULL;
    char pathbuf[4096];
    int index;
    int ret;

    if(!enif_inspect_binary(env, argv[0], &path) || !enif_get_int(env, argv[1], &index)) {
        return enif_make_badarg(env);
    }
    if(path.size >= sizeof(pathbuf) || memchr(path.data, '\0', path.size) != NULL) {
        return enif_make_badarg(env);
    }
    memcpy(pathbuf, path.data, path.size);
    pathbuf[path.size] = '\0';

    struct tls_log log = {.used = 0, .print_prefix = 1, .truncated = 0};
    if(!enif_alloc_binary(LOG_LIMIT + sizeof LOG_TRUNCATED - 1, &log.logbuf)) {
        return enif_raise_exception(env, enif_make_atom(env, "enomem"));
    }
    logger = &log;

    ret = avformat_open_input(&ctx, pathbuf, NULL, NULL);
    if(ret < 0) {
        return make_av_error(env, atom_open_failed, ret, take_log(env, &log));
    }
    if(index < 0 || (unsigned)index >= ctx->nb_streams) {
        avformat_close_input(&ctx);
        take_log(env, &log);
        return enif_make_badarg(env);
    }
    if(strcmp(ctx->iformat->name, "matroska,webm") != 0) {
        avformat_close_input(&ctx);
        return enif_make_tuple2(env, atom_error,
            enif_make_tuple3(env, enif_make_atom(env, "no_index"),
                             make_string(env, "only Matroska's Cues are read"), take_log(env, &log)));
    }

    AVStream *st = ctx->streams[index];
    av_seek_frame(ctx, index, 0, 0);
    if(avformat_index_get_entries_count(st) < 1) {
        avformat_close_input(&ctx);
        return enif_make_tuple2(env, atom_error,
            enif_make_tuple3(env, enif_make_atom(env, "no_index"),
                             make_string(env, "the Cues don't list this stream"), take_log(env, &log)));
    }
    for(unsigned i = 0; i < ctx->nb_streams; i++) {
        ctx->streams[i]->discard = (int)i == index ? AVDISCARD_DEFAULT : AVDISCARD_ALL;
    }

    packet = av_packet_alloc();
    if(packet == NULL) {
        avformat_close_input(&ctx);
        take_log(env, &log);
        return enif_raise_exception(env, enif_make_atom(env, "enomem"));
    }
    int64_t from = avio_tell(ctx->pb);
    ERL_NIF_TERM data;
    int found = 0;
    while((ret = av_read_frame(ctx, packet)) >= 0) {
        if(packet->stream_index == index && packet->size > 0) {
            unsigned char *bytes = enif_make_new_binary(env, (size_t)packet->size, &data);
            memcpy(bytes, packet->data, (size_t)packet->size);
            found = 1;
            av_packet_unref(packet);
            break;
        }
        av_packet_unref(packet);
        if(avio_tell(ctx->pb) - from > FIRST_PACKET_READ_LIMIT) {
            break;
        }
    }
    av_packet_free(&packet);
    if(ret < 0 && ret != AVERROR_EOF) {
        avformat_close_input(&ctx);
        return make_av_error(env, enif_make_atom(env, "read_failed"), ret, take_log(env, &log));
    }
    if(!found) {
        avformat_close_input(&ctx);
        return enif_make_tuple2(env, atom_error,
            enif_make_tuple3(env, enif_make_atom(env, "no_packet"),
                             make_string(env, "no packet of the stream near its first Cue"),
                             take_log(env, &log)));
    }

    MapBuilder result = {0};
    put(env, &result, "data", data);
    avformat_close_input(&ctx);
    put(env, &result, "log", take_log(env, &log));
    return enif_make_tuple2(env, atom_ok, make_map(env, &result));
}

static void thalia_log(void *avcl, int level, const char *fmt, va_list vl) {
    struct tls_log *log = logger;

    /* Not inside a probe on this thread: behave as FFmpeg would. */
    if(log == NULL) {
        av_log_default_callback(avcl, level, fmt, vl);
        return;
    }
    if(level > av_log_get_level() || log->truncated) {
        return;
    }

    char line[1024];
    int len = av_log_format_line2(avcl, level, fmt, vl, line, sizeof line, &log->print_prefix);
    if(len < 0) {
        return;
    }
    /* len is what the line would have been; longer lines were cut to fit (NUL excluded). */
    size_t n = (size_t)len < sizeof line ? (size_t)len : sizeof line - 1;

    if(log->used + n > LOG_LIMIT) {
        memcpy(log->logbuf.data + log->used, LOG_TRUNCATED, sizeof LOG_TRUNCATED - 1);
        log->used += sizeof LOG_TRUNCATED - 1;
        log->truncated = 1;
        return;
    }
    memcpy(log->logbuf.data + log->used, line, n);
    log->used += n;
}

/* Atoms are global to the VM and never freed, so they can be made once here and kept. */
static int load_cb(ErlNifEnv *env, void **priv_data, ERL_NIF_TERM load_info) {
    atom_ok = enif_make_atom(env, "ok");
    atom_error = enif_make_atom(env, "error");
    atom_nil = enif_make_atom(env, "nil");
    atom_true = enif_make_atom(env, "true");
    atom_false = enif_make_atom(env, "false");
    atom_open_failed = enif_make_atom(env, "open_failed");
    atom_no_stream_info = enif_make_atom(env, "no_stream_info");

    av_log_set_callback(thalia_log);
    return 0;
}

static ErlNifFunc nif_funcs[] = {
    {"avcodec_version", 0, avcodec_version_nif},
    {"probe", 1, probe_nif, ERL_NIF_DIRTY_JOB_IO_BOUND},
    {"keyframes", 2, keyframes_nif, ERL_NIF_DIRTY_JOB_IO_BOUND},
    {"index_keyframes", 2, index_keyframes_nif, ERL_NIF_DIRTY_JOB_IO_BOUND},
    {"first_packet", 2, first_packet_nif, ERL_NIF_DIRTY_JOB_IO_BOUND},
};

ERL_NIF_INIT(Elixir.Thalia.Probe.NIF, nif_funcs, load_cb, NULL, NULL, NULL)
