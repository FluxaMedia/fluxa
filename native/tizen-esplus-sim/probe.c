#include <dlfcn.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>

static volatile int got_ready;
static volatile int got_prepared;
static volatile int got_eos;
static volatile int got_seek_ready;
static volatile int got_seek_done;

#ifdef ESPLUS_LEGACY
#define AUDIO_MIME 9
#define VIDEO_PTS 100000000ULL
#define VIDEO_DUR 33000000ULL
#else
#define AUDIO_MIME 8
#define VIDEO_PTS 100ULL
#define VIDEO_DUR 33ULL
#endif

#ifdef ESPLUS_LEGACY

static void on_error(int code) { printf("error 0x%x\n", code); got_prepared = -1; }
static void on_buffer(int type, int status) { (void)type; (void)status; }
static void on_eos(void) { got_eos = 1; }
static void on_conflict(void) {}
static void on_ready(int type) { got_ready |= 1 << type; }
static void on_prepared(bool ok) { got_prepared = ok ? 1 : -1; }
static void on_ready_seek(int type, uint64_t at) { (void)at; got_seek_ready |= 1 << type; }
static void on_seek_done(void) { got_seek_done = 1; }

#define SET_CB(h, name, cb) ((int (*)(void *, void *))sym(#name))(h, (void *)(cb))

#else

static void on_error(int code, void *ud) { (void)ud; printf("error 0x%x\n", code); got_prepared = -1; }
static void on_buffer(int type, int status, void *ud) { (void)type; (void)status; (void)ud; }
static void on_eos(void *ud) { (void)ud; got_eos = 1; }
static void on_conflict(void *ud) { (void)ud; }
static void on_ready(int type, void *ud) { (void)ud; got_ready |= 1 << type; }
static void on_prepared(bool ok, void *ud) { (void)ud; got_prepared = ok ? 1 : -1; }
static void on_ready_seek(int type, uint64_t at, void *ud) { (void)at; (void)ud; got_seek_ready |= 1 << type; }
static void on_seek_done(void *ud) { (void)ud; got_seek_done = 1; }

#define SET_CB(h, name, cb) ((int (*)(void *, void *, void *))sym(#name))(h, (void *)(cb), NULL)

#endif

static void *lib;

static void *sym(const char *name)
{
    char full[128];
    snprintf(full, sizeof(full), "esplusplayer_%s", name);
    return dlsym(lib, full);
}

static int wait_flag(volatile int *flag, int want)
{
    for (int i = 0; i < 200; i++) {
        if (*flag == want)
            return 0;
        usleep(10000);
    }
    return -1;
}

int main(void)
{
    lib = dlopen("libesplusplayer.so", RTLD_NOW | RTLD_GLOBAL);
    if (!lib) {
        fprintf(stderr, "dlopen: %s\n", dlerror());
        return 1;
    }

#ifndef ESPLUS_LEGACY
    int (*size_pkt)(void) = sym("get_size_of_esplusplayer_es_packet");
    int (*size_video)(void) = sym("get_size_of_esplusplayer_video_stream_info");
    int (*size_audio)(void) = sym("get_size_of_esplusplayer_audio_stream_info");
    if (!size_pkt || !size_video || !size_audio) {
        fprintf(stderr, "missing size getters\n");
        return 1;
    }
    printf("sizes packet=%d video=%d audio=%d\n", size_pkt(), size_video(), size_audio());
#endif

#ifdef ESPLUS_LEGACY
    void *(*create)(void) = sym("create");
    int (*openf)(void *) = sym("open");
    int (*set_video)(void *, void *) = sym("add_video_stream_info");
    int (*set_audio)(void *, void *) = sym("add_audio_stream_info");
#else
    void *(*create)(void) = sym("create");
    int (*openf)(void *) = sym("open");
    int (*set_video)(void *, void *) = sym("set_video_stream_info");
    int (*set_audio)(void *, void *) = sym("set_audio_stream_info");
#endif
    int (*prepare)(void *) = sym("prepare_async");
    int (*start)(void *) = sym("start");
    int (*stop)(void *) = sym("stop");
    int (*closef)(void *) = sym("close");
    int (*submit)(void *, void *) = sym("submit_packet");
    int (*seek)(void *, uint64_t) = sym("seek");
    int (*playing_time)(void *, uint64_t *) = sym("get_playing_time");
    int (*destroy)(void *) = sym("destroy");
    if (!create || !openf || !set_video || !set_audio || !prepare || !start ||
        !stop || !closef || !submit || !seek || !playing_time) {
        fprintf(stderr, "missing required symbol\n");
        return 1;
    }

#ifdef ESPLUS_LEGACY
    const int ok = 1;
#else
    const int ok = 0;
#endif
    void *h = create();
    if (!h) {
        fprintf(stderr, "create failed\n");
        return 1;
    }
    if (openf(h) != ok) {
        fprintf(stderr, "open failed\n");
        return 1;
    }

    SET_CB(h, set_error_cb, on_error);
    SET_CB(h, set_buffer_status_cb, on_buffer);
    SET_CB(h, set_eos_cb, on_eos);
    SET_CB(h, set_resource_conflicted_cb, on_conflict);
    SET_CB(h, set_ready_to_prepare_cb, on_ready);
    SET_CB(h, set_prepare_async_done_cb, on_prepared);
    SET_CB(h, set_ready_to_seek_cb, on_ready_seek);
    SET_CB(h, set_seek_done_cb, on_seek_done);

    struct {
        char *codec_data;
        uint32_t codec_data_length;
        uint32_t mime_type, width, height, max_width, max_height;
        uint32_t framerate_num, framerate_den;
    } vi = {0, 0, 2, 320, 180, 1920, 1080, 30, 1};
    struct {
        char *codec_data;
        uint32_t codec_data_length;
        uint32_t mime_type, bitrate, channels, sample_rate;
    } ai = {0, 0, AUDIO_MIME, 48000 * 2 * 16, 2, 48000};

    if (set_video(h, &vi) != ok || set_audio(h, &ai) != ok) {
        fprintf(stderr, "stream info failed\n");
        return 1;
    }
    if (prepare(h) != ok) {
        fprintf(stderr, "prepare_async failed\n");
        return 1;
    }
    if (wait_flag(&got_prepared, 1) != 0) {
        fprintf(stderr, "prepare callback timeout (%d)\n", got_prepared);
        return 1;
    }
    if (start(h) != ok) {
        fprintf(stderr, "start failed\n");
        return 1;
    }

    uint8_t video_data[16] = {0};
    struct {
        uint32_t type;
        char *buffer;
        uint32_t buffer_size;
        uint64_t pts, duration;
        void *matroska_color;
        uint32_t hdr10p_size;
        char *hdr10p;
    } pkt = {1, (char *)video_data, sizeof(video_data), VIDEO_PTS, VIDEO_DUR, 0, 0, 0};
    if (submit(h, &pkt) != 4) {
        fprintf(stderr, "submit video failed\n");
        return 1;
    }
    pkt.type = 0;
    pkt.buffer_size = 8;
    if (submit(h, &pkt) != 4) {
        fprintf(stderr, "submit audio failed\n");
        return 1;
    }
    if (seek(h, 500) != ok) {
        fprintf(stderr, "seek failed\n");
        return 1;
    }
    if (wait_flag(&got_seek_done, 1) != 0) {
        fprintf(stderr, "seek callback timeout\n");
        return 1;
    }
    uint64_t ms = 0;
    if (playing_time(h, &ms) != ok) {
        fprintf(stderr, "get_playing_time failed\n");
        return 1;
    }

    printf("ready=%d prepared=%d seek_ready=%d seek_done=%d position=%llu\n",
           got_ready, got_prepared, got_seek_ready, got_seek_done,
           (unsigned long long)ms);
    int bad = got_ready != 3 || got_seek_ready != 3 || got_seek_done != 1;

    stop(h);
    closef(h);
    if (destroy)
        destroy(h);

    printf(bad ? "FAIL\n" : "PASS\n");
    return bad;
}
