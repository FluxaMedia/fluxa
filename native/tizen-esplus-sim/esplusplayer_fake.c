#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <stdarg.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <time.h>
#include <unistd.h>

#ifdef ESPLUS_LEGACY
#define OK 1
#define ERR 0
#else
#define OK 0
#define ERR -1
#endif

#define EXPORT __attribute__((visibility("default")))
#ifdef ESPLUS_LEGACY
#define PTS_MS(pkt) ((int64_t)((pkt)->pts / 1000000ULL))
#define DUR_MS(pkt) ((uint64_t)((pkt)->duration / 1000000ULL))
#else
#define PTS_MS(pkt) ((int64_t)(pkt)->pts)
#define DUR_MS(pkt) ((uint64_t)(pkt)->duration)
#endif

enum { ST_NONE = 0, ST_IDLE = 1, ST_READY = 2, ST_PLAYING = 3, ST_PAUSED = 4 };

enum { SUBMIT_NOT_PREPARED = 0, SUBMIT_INVALID = 1, SUBMIT_OOM = 2, SUBMIT_FULL = 3, SUBMIT_SUCCESS = 4 };

typedef struct {
    char *codec_data;
    uint32_t codec_data_length;
    uint32_t mime_type;
    uint32_t bitrate;
    uint32_t channels;
    uint32_t sample_rate;
} audio_info;

typedef struct {
    char *codec_data;
    uint32_t codec_data_length;
    uint32_t mime_type;
    uint32_t width, height, max_width, max_height;
    uint32_t framerate_num, framerate_den;
} video_info;

typedef struct {
    uint32_t type;
    char *buffer;
    uint32_t buffer_size;
    uint64_t pts;
    uint64_t duration;
    void *matroska_color_info;
    uint32_t hdr10p_metadata_size;
    char *hdr10p_metadata;
} es_packet;

_Static_assert(sizeof(audio_info) == (sizeof(void *) == 4 ? 24 : 32), "audio stream info size");
_Static_assert(sizeof(video_info) == (sizeof(void *) == 4 ? 36 : 40), "video stream info size");
_Static_assert(sizeof(es_packet) == (sizeof(void *) == 4 ? 48 : 64), "packet size");

enum { EV_READY_PREPARE, EV_PREPARED, EV_READY_SEEK, EV_SEEK_DONE, EV_EOS, EV_BUFFER, EV_ERROR };

typedef struct {
    int kind;
    int a;
    int b;
    uint64_t t;
    int64_t due;
} event;

typedef struct {
    int id;
    int state;
    bool has_audio, has_video;
    audio_info ai;
    video_info vi;
    int display_type;
    void *window;
    int rect[4];
    int display_mode;
    bool visible;

    int64_t base_ms;
    int64_t start_ns;
    bool clock_running;

    int64_t last_pts_ms[2];
    bool last_pts_valid[2];
    int64_t first_pts_ms[2];
    bool first_pts_valid[2];
    int submit_seq[2];
    int full_every;
    int buffer_ahead_ms;

    bool dumps_opened;
    FILE *audio_fp;
    uint32_t audio_bytes;
    uint32_t audio_rate;
    uint32_t audio_channels;
    FILE *video_fp;
    FILE *video_idx;

    void *cb_error, *cb_buffer, *cb_eos, *cb_conflict;
    void *cb_ready, *cb_prepared, *cb_ready_seek, *cb_seek_done;
    void *ud_error, *ud_buffer, *ud_eos, *ud_conflict;
    void *ud_ready, *ud_prepared, *ud_ready_seek, *ud_seek_done;

    pthread_t thread;
    pthread_mutex_t mu;
    pthread_cond_t cv;
    bool started;
    bool quit;
    event queue[256];
    int qhead, qtail;
} player;

#ifdef ESPLUS_LEGACY

typedef void (*cb_error_t)(int);
typedef void (*cb_buffer_t)(int, int);
typedef void (*cb_void_t)(void);
typedef void (*cb_ready_t)(int);
typedef void (*cb_prepared_t)(bool);
typedef void (*cb_seek_t)(int, uint64_t);

#define CALL_ERROR(p, e) ((cb_error_t)(p)->cb_error)((e))
#define CALL_BUFFER(p, t, s) ((cb_buffer_t)(p)->cb_buffer)((t), (s))
#define CALL_EOS(p) ((cb_void_t)(p)->cb_eos)()
#define CALL_CONFLICT(p) ((cb_void_t)(p)->cb_conflict)()
#define CALL_READY(p, t) ((cb_ready_t)(p)->cb_ready)((t))
#define CALL_PREPARED(p, ok) ((cb_prepared_t)(p)->cb_prepared)((ok))
#define CALL_READY_SEEK(p, t, at) ((cb_seek_t)(p)->cb_ready_seek)((t), (at))
#define CALL_SEEK_DONE(p) ((cb_void_t)(p)->cb_seek_done)()

#else

typedef void (*cb_error_t)(int, void *);
typedef void (*cb_buffer_t)(int, int, void *);
typedef void (*cb_void_t)(void *);
typedef void (*cb_ready_t)(int, void *);
typedef void (*cb_prepared_t)(bool, void *);
typedef void (*cb_seek_t)(int, uint64_t, void *);

#define CALL_ERROR(p, e) ((cb_error_t)(p)->cb_error)((e), (p)->ud_error)
#define CALL_BUFFER(p, t, s) ((cb_buffer_t)(p)->cb_buffer)((t), (s), (p)->ud_buffer)
#define CALL_EOS(p) ((cb_void_t)(p)->cb_eos)((p)->ud_eos)
#define CALL_CONFLICT(p) ((cb_void_t)(p)->cb_conflict)((p)->ud_conflict)
#define CALL_READY(p, t) ((cb_ready_t)(p)->cb_ready)((t), (p)->ud_ready)
#define CALL_PREPARED(p, ok) ((cb_prepared_t)(p)->cb_prepared)((ok), (p)->ud_prepared)
#define CALL_READY_SEEK(p, t, at) ((cb_seek_t)(p)->cb_ready_seek)((t), (at), (p)->ud_ready_seek)
#define CALL_SEEK_DONE(p) ((cb_void_t)(p)->cb_seek_done)((p)->ud_seek_done)

#endif

static int64_t now_ns(void)
{
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (int64_t)ts.tv_sec * 1000000000LL + ts.tv_nsec;
}

static int env_int(const char *name, int def)
{
    const char *s = getenv(name);
    return s && *s ? atoi(s) : def;
}

static bool verbose(void)
{
    static int v = -1;
    if (v < 0)
        v = getenv("ESPLUS_FAKE_VERBOSE") ? 1 : 0;
    return v;
}

static const char *state_name(int st)
{
    static const char *const names[] = {"NONE", "IDLE", "READY", "PLAYING", "PAUSED"};
    return st >= 0 && st < 5 ? names[st] : "?";
}

static void log_call(player *p, const char *fmt, ...)
{
    if (!verbose())
        return;
    va_list ap;
    va_start(ap, fmt);
    fprintf(stderr, "esplus-fake[%d:%s]: ", p ? p->id : -1, p ? state_name(p->state) : "-");
    vfprintf(stderr, fmt, ap);
    fprintf(stderr, "\n");
    va_end(ap);
}

static void enqueue_locked(player *p, int kind, int a, int b, uint64_t t, int64_t delay_ms)
{
    if (p->qtail - p->qhead >= (int)(sizeof(p->queue) / sizeof(p->queue[0])))
        return;
    event *ev = &p->queue[p->qtail++ % (sizeof(p->queue) / sizeof(p->queue[0]))];
    ev->kind = kind;
    ev->a = a;
    ev->b = b;
    ev->t = t;
    ev->due = now_ns() + delay_ms * 1000000LL;
    pthread_cond_signal(&p->cv);
}

static void dispatch(player *p, const event *ev)
{
    switch (ev->kind) {
    case EV_READY_PREPARE:
        if (p->cb_ready)
            CALL_READY(p, ev->a);
        break;
    case EV_PREPARED:
        if (p->cb_prepared)
            CALL_PREPARED(p, ev->a != 0);
        break;
    case EV_READY_SEEK:
        if (p->cb_ready_seek)
            CALL_READY_SEEK(p, ev->a, ev->t);
        break;
    case EV_SEEK_DONE:
        if (p->cb_seek_done)
            CALL_SEEK_DONE(p);
        break;
    case EV_EOS:
        if (p->cb_eos)
            CALL_EOS(p);
        break;
    case EV_BUFFER:
        if (p->cb_buffer)
            CALL_BUFFER(p, ev->a, ev->b);
        break;
    case EV_ERROR:
        if (p->cb_error)
            CALL_ERROR(p, ev->a);
        break;
    }
}

static void *worker(void *arg)
{
    player *p = arg;
    for (;;) {
        pthread_mutex_lock(&p->mu);
        while (!p->quit && p->qhead == p->qtail)
            pthread_cond_wait(&p->cv, &p->mu);
        if (p->quit && p->qhead == p->qtail) {
            pthread_mutex_unlock(&p->mu);
            return NULL;
        }
        event ev = p->queue[p->qhead % (sizeof(p->queue) / sizeof(p->queue[0]))];
        int64_t delay = ev.due - now_ns();
        if (delay > 0) {
            struct timespec ts = {.tv_sec = (time_t)(ev.due / 1000000000LL),
                                  .tv_nsec = (long)(ev.due % 1000000000LL)};
            pthread_cond_timedwait(&p->cv, &p->mu, &ts);
            if (now_ns() < ev.due) {
                pthread_mutex_unlock(&p->mu);
                continue;
            }
        }
        p->qhead++;
        pthread_mutex_unlock(&p->mu);
        dispatch(p, &ev);
    }
}

static void pos_update(player *p)
{
    if (p->clock_running) {
        p->base_ms = (now_ns() - p->start_ns) / 1000000LL;
        p->clock_running = false;
    }
}

static void open_dumps(player *p)
{
    if (p->dumps_opened)
        return;
    const char *dir = getenv("ESPLUS_FAKE_DUMP");
    if (!dir || !*dir)
        return;
    p->dumps_opened = true;
    mkdir(dir, 0755);

    char path[1024];
    snprintf(path, sizeof(path), "%s/audio.wav", dir);
    p->audio_fp = fopen(path, "wb");
    if (p->audio_fp) {
        uint8_t hdr[44] = {'R', 'I', 'F', 'F', 0, 0, 0, 0, 'W', 'A', 'V', 'E',
                           'f', 'm', 't', ' ', 16, 0, 0, 0, 1, 0, 2, 0,
                           0, 0, 0, 0, 0, 0, 0, 0, 4, 0, 16, 0, 'd', 'a', 't', 'a', 0, 0, 0, 0};
        fwrite(hdr, 1, sizeof(hdr), p->audio_fp);
    }

    snprintf(path, sizeof(path), "%s/video.bin", dir);
    p->video_fp = fopen(path, "wb");
    snprintf(path, sizeof(path), "%s/video.idx", dir);
    p->video_idx = fopen(path, "w");
    if (p->video_idx)
        fprintf(p->video_idx, "# pts_ms duration_ms bytes mime size\n");
}

static void finish_dumps(player *p)
{
    if (p->audio_fp) {
        uint32_t data = p->audio_bytes;
        uint32_t rate = p->audio_rate ? p->audio_rate : 48000;
        uint32_t channels = p->audio_channels ? p->audio_channels : 2;
        uint32_t byte_rate = rate * channels * 2;
        fseek(p->audio_fp, 4, SEEK_SET);
        uint32_t riff = 36 + data;
        fwrite(&riff, 4, 1, p->audio_fp);
        fseek(p->audio_fp, 24, SEEK_SET);
        fwrite(&rate, 4, 1, p->audio_fp);
        fwrite(&byte_rate, 4, 1, p->audio_fp);
        uint16_t align = channels * 2;
        uint16_t bits = 16;
        fwrite(&align, 2, 1, p->audio_fp);
        fwrite(&bits, 2, 1, p->audio_fp);
        fseek(p->audio_fp, 40, SEEK_SET);
        fwrite(&data, 4, 1, p->audio_fp);
        fclose(p->audio_fp);
        p->audio_fp = NULL;
    }
    if (p->video_fp) {
        fclose(p->video_fp);
        p->video_fp = NULL;
    }
    if (p->video_idx) {
        fclose(p->video_idx);
        p->video_idx = NULL;
    }
    p->dumps_opened = false;
}

EXPORT void *esplusplayer_create(void)
{
    static int next_id = 1;
    player *p = calloc(1, sizeof(*p));
    if (!p)
        return NULL;
    p->id = next_id++;
    p->state = ST_NONE;
    p->full_every = env_int("ESPLUS_FAKE_FULL_EVERY", 0);
    p->buffer_ahead_ms = env_int("ESPLUS_FAKE_AHEAD_MS", 1000);
    pthread_mutex_init(&p->mu, NULL);
    pthread_condattr_t cattr;
    pthread_condattr_init(&cattr);
    pthread_condattr_setclock(&cattr, CLOCK_MONOTONIC);
    pthread_cond_init(&p->cv, &cattr);
    pthread_condattr_destroy(&cattr);
    if (pthread_create(&p->thread, NULL, worker, p) != 0) {
        free(p);
        return NULL;
    }
    p->started = true;
    log_call(p, "create");
    return p;
}

EXPORT int esplusplayer_open(player *p)
{
    if (!p)
        return ERR;
    pthread_mutex_lock(&p->mu);
    if (p->state != ST_NONE) {
        pthread_mutex_unlock(&p->mu);
        return ERR;
    }
    p->state = ST_IDLE;
    pthread_mutex_unlock(&p->mu);
    log_call(p, "open");
    return OK;
}

EXPORT int esplusplayer_close(player *p)
{
    if (!p)
        return ERR;
    pthread_mutex_lock(&p->mu);
    p->state = ST_NONE;
    p->has_audio = p->has_video = false;
    p->clock_running = false;
    p->base_ms = 0;
    p->first_pts_valid[0] = p->first_pts_valid[1] = false;
    pthread_mutex_unlock(&p->mu);
    finish_dumps(p);
    log_call(p, "close");
    return OK;
}

#ifndef ESPLUS_LEGACY
EXPORT int esplusplayer_destroy(player *p)
{
    if (!p)
        return ERR;
    pthread_mutex_lock(&p->mu);
    p->quit = true;
    pthread_cond_broadcast(&p->cv);
    pthread_mutex_unlock(&p->mu);
    if (p->started)
        pthread_join(p->thread, NULL);
    finish_dumps(p);
    log_call(p, "destroy");
    pthread_mutex_destroy(&p->mu);
    pthread_cond_destroy(&p->cv);
    free(p);
    return OK;
}
#endif

#ifndef ESPLUS_LEGACY
EXPORT int esplusplayer_set_audio_stream_info(player *p, audio_info *info)
#else
EXPORT int esplusplayer_add_audio_stream_info(player *p, audio_info *info)
#endif
{
    if (!p || !info)
        return ERR;
    pthread_mutex_lock(&p->mu);
    if (p->state == ST_NONE || p->state >= ST_PLAYING) {
        pthread_mutex_unlock(&p->mu);
        return ERR;
    }
    p->ai = *info;
    p->has_audio = true;
    p->audio_rate = info->sample_rate;
    p->audio_channels = info->channels;
    open_dumps(p);
    pthread_mutex_unlock(&p->mu);
    log_call(p, "audio info mime=%u rate=%u ch=%u", info->mime_type, info->sample_rate,
             info->channels);
    return OK;
}

#ifndef ESPLUS_LEGACY
EXPORT int esplusplayer_set_video_stream_info(player *p, video_info *info)
#else
EXPORT int esplusplayer_add_video_stream_info(player *p, video_info *info)
#endif
{
    if (!p || !info)
        return ERR;
    pthread_mutex_lock(&p->mu);
    if (p->state == ST_NONE || p->state >= ST_PLAYING) {
        pthread_mutex_unlock(&p->mu);
        return ERR;
    }
    p->vi = *info;
    p->has_video = true;
    open_dumps(p);
    pthread_mutex_unlock(&p->mu);
    log_call(p, "video info mime=%u %ux%u", info->mime_type, info->width, info->height);
    return OK;
}

EXPORT int esplusplayer_prepare_async(player *p)
{
    if (!p)
        return ERR;
    pthread_mutex_lock(&p->mu);
    if (p->state != ST_IDLE || (!p->has_audio && !p->has_video)) {
        pthread_mutex_unlock(&p->mu);
        return ERR;
    }
    p->state = ST_READY;
    if (p->has_audio)
        enqueue_locked(p, EV_READY_PREPARE, 0, 0, 0, 5);
    if (p->has_video)
        enqueue_locked(p, EV_READY_PREPARE, 1, 0, 0, 5);
    enqueue_locked(p, EV_PREPARED, 1, 0, 0, env_int("ESPLUS_FAKE_PREPARE_MS", 50));
    pthread_mutex_unlock(&p->mu);
    log_call(p, "prepare_async");
    return OK;
}

EXPORT int esplusplayer_start(player *p)
{
    if (!p)
        return ERR;
    pthread_mutex_lock(&p->mu);
    if (p->state != ST_READY && p->state != ST_PAUSED) {
        pthread_mutex_unlock(&p->mu);
        return ERR;
    }
    if (p->base_ms == 0) {
        if (p->has_audio && p->first_pts_valid[0])
            p->base_ms = p->first_pts_ms[0];
        else if (p->has_video && p->first_pts_valid[1])
            p->base_ms = p->first_pts_ms[1];
    }
    p->state = ST_PLAYING;
    p->start_ns = now_ns();
    p->clock_running = true;
    if (p->has_audio)
        enqueue_locked(p, EV_BUFFER, 0, 0, 0, 0);
    if (p->has_video)
        enqueue_locked(p, EV_BUFFER, 1, 0, 0, 0);
    pthread_mutex_unlock(&p->mu);
    log_call(p, "start");
    return OK;
}

EXPORT int esplusplayer_stop(player *p)
{
    if (!p)
        return ERR;
    pthread_mutex_lock(&p->mu);
    pos_update(p);
    p->state = ST_IDLE;
    pthread_mutex_unlock(&p->mu);
    log_call(p, "stop");
    return OK;
}

EXPORT int esplusplayer_pause(player *p)
{
    if (!p)
        return ERR;
    pthread_mutex_lock(&p->mu);
    if (p->state != ST_PLAYING) {
        pthread_mutex_unlock(&p->mu);
        return ERR;
    }
    pos_update(p);
    p->state = ST_PAUSED;
    pthread_mutex_unlock(&p->mu);
    log_call(p, "pause");
    return OK;
}

EXPORT int esplusplayer_resume(player *p)
{
    if (!p)
        return ERR;
    pthread_mutex_lock(&p->mu);
    if (p->state != ST_PAUSED) {
        pthread_mutex_unlock(&p->mu);
        return ERR;
    }
    p->state = ST_PLAYING;
    p->start_ns = now_ns();
    p->clock_running = true;
    pthread_mutex_unlock(&p->mu);
    log_call(p, "resume");
    return OK;
}

EXPORT int esplusplayer_seek(player *p, uint64_t time)
{
    if (!p)
        return ERR;
    pthread_mutex_lock(&p->mu);
    if (p->state == ST_NONE) {
        pthread_mutex_unlock(&p->mu);
        return ERR;
    }
    p->base_ms = (int64_t)time;
    p->first_pts_valid[0] = p->first_pts_valid[1] = false;
    if (p->state == ST_PLAYING) {
        p->start_ns = now_ns();
        p->clock_running = true;
    }
    if (p->state >= ST_READY) {
        int64_t d = env_int("ESPLUS_FAKE_SEEK_MS", 20);
        for (int t = 0; t < 2; t++) {
            bool on = t ? p->has_video : p->has_audio;
            if (on)
                enqueue_locked(p, EV_READY_SEEK, t, 0, time, 2);
        }
        enqueue_locked(p, EV_SEEK_DONE, 0, 0, 0, d);
    }
    pthread_mutex_unlock(&p->mu);
    log_call(p, "seek %llu", (unsigned long long)time);
    return OK;
}

EXPORT int esplusplayer_get_playing_time(player *p, uint64_t *time)
{
    if (!p || !time)
        return ERR;
    pthread_mutex_lock(&p->mu);
    int64_t ms = p->clock_running ? p->base_ms + (now_ns() - p->start_ns) / 1000000LL : p->base_ms;
    *time = ms < 0 ? 0 : (uint64_t)ms;
    pthread_mutex_unlock(&p->mu);
    return OK;
}

#ifndef ESPLUS_LEGACY
EXPORT int esplusplayer_get_state(player *p)
{
    if (!p)
        return ST_NONE;
    pthread_mutex_lock(&p->mu);
    int st = p->state;
    pthread_mutex_unlock(&p->mu);
    return st;
}
#endif

EXPORT int esplusplayer_set_ecore_display(player *p, int type, void *window, int x, int y, int w,
                                          int h)
{
    if (!p)
        return ERR;
    pthread_mutex_lock(&p->mu);
    p->display_type = type;
    p->window = window;
    p->rect[0] = x;
    p->rect[1] = y;
    p->rect[2] = w;
    p->rect[3] = h;
    pthread_mutex_unlock(&p->mu);
    log_call(p, "display type=%d win=%p %dx%d+%d+%d", type, window, w, h, x, y);
    return OK;
}

EXPORT int esplusplayer_set_display_mode(player *p, int mode)
{
    if (!p)
        return ERR;
    pthread_mutex_lock(&p->mu);
    p->display_mode = mode;
    pthread_mutex_unlock(&p->mu);
    log_call(p, "display mode %d", mode);
    return OK;
}

EXPORT int esplusplayer_set_display_roi(player *p, int x, int y, int w, int h)
{
    if (!p)
        return ERR;
    pthread_mutex_lock(&p->mu);
    p->rect[0] = x;
    p->rect[1] = y;
    p->rect[2] = w;
    p->rect[3] = h;
    pthread_mutex_unlock(&p->mu);
    log_call(p, "roi %dx%d+%d+%d", w, h, x, y);
    return OK;
}

EXPORT int esplusplayer_set_display_visible(player *p, bool visible)
{
    if (!p)
        return ERR;
    pthread_mutex_lock(&p->mu);
    p->visible = visible;
    pthread_mutex_unlock(&p->mu);
    log_call(p, "visible %d", visible);
    return OK;
}

EXPORT int esplusplayer_submit_packet(player *p, es_packet *pkt)
{
    if (!p || !pkt)
        return SUBMIT_INVALID;
    pthread_mutex_lock(&p->mu);
    if (p->state < ST_READY || (pkt->type > 1)) {
        pthread_mutex_unlock(&p->mu);
        return SUBMIT_NOT_PREPARED;
    }
    int type = (int)pkt->type;
    if (pkt->buffer_size == 0) {
        enqueue_locked(p, EV_EOS, type, 0, 0, 0);
        pthread_mutex_unlock(&p->mu);
        return SUBMIT_SUCCESS;
    }
    if (p->full_every > 0 && (++p->submit_seq[type] % p->full_every) == 0) {
        enqueue_locked(p, EV_BUFFER, type, 0, 0, env_int("ESPLUS_FAKE_RETRY_MS", 10));
        pthread_mutex_unlock(&p->mu);
        return SUBMIT_FULL;
    }
    int64_t pts_ms = PTS_MS(pkt);
    if (p->state == ST_PLAYING && p->buffer_ahead_ms > 0) {
        int64_t now_ms = p->base_ms + (now_ns() - p->start_ns) / 1000000LL;
        if (pts_ms > now_ms + p->buffer_ahead_ms) {
            enqueue_locked(p, EV_BUFFER, type, 0, 0, env_int("ESPLUS_FAKE_RETRY_MS", 10));
            pthread_mutex_unlock(&p->mu);
            return SUBMIT_FULL;
        }
    }
    if (type == 0 && p->audio_fp) {
        fwrite(pkt->buffer, 1, pkt->buffer_size, p->audio_fp);
        p->audio_bytes += pkt->buffer_size;
    } else if (type == 1) {
        if (p->video_fp)
            fwrite(pkt->buffer, 1, pkt->buffer_size, p->video_fp);
        if (p->video_idx)
            fprintf(p->video_idx, "%lld %llu %u %u %u\n", (long long)pts_ms,
                    (unsigned long long)DUR_MS(pkt), pkt->buffer_size,
                    pkt->type, p->vi.mime_type);
    }
    if (!p->first_pts_valid[type]) {
        p->first_pts_ms[type] = pts_ms;
        p->first_pts_valid[type] = true;
    }
    p->last_pts_ms[type] = pts_ms;
    p->last_pts_valid[type] = true;
    pthread_mutex_unlock(&p->mu);
    return SUBMIT_SUCCESS;
}

EXPORT int esplusplayer_submit_eos_packet(player *p, int type)
{
    if (!p)
        return SUBMIT_INVALID;
    pthread_mutex_lock(&p->mu);
    if (p->state < ST_READY) {
        pthread_mutex_unlock(&p->mu);
        return SUBMIT_NOT_PREPARED;
    }
    enqueue_locked(p, EV_EOS, type, 0, 0, env_int("ESPLUS_FAKE_EOS_MS", 10));
    pthread_mutex_unlock(&p->mu);
    log_call(p, "eos %d", type);
    return SUBMIT_SUCCESS;
}

#ifndef ESPLUS_LEGACY
EXPORT int esplusplayer_activate(player *p, int type)
{
    (void)type;
    return p ? OK : ERR;
}

EXPORT int esplusplayer_deactivate(player *p, int type)
{
    (void)type;
    return p ? OK : ERR;
}
#endif

#ifdef ESPLUS_LEGACY

EXPORT int esplusplayer_set_error_cb(player *p, void *cb)
{
    if (!p) return ERR;
    p->cb_error = cb;
    return OK;
}
EXPORT int esplusplayer_set_buffer_status_cb(player *p, void *cb)
{
    if (!p) return ERR;
    p->cb_buffer = cb;
    return OK;
}
EXPORT int esplusplayer_set_eos_cb(player *p, void *cb)
{
    if (!p) return ERR;
    p->cb_eos = cb;
    return OK;
}
EXPORT int esplusplayer_set_resource_conflicted_cb(player *p, void *cb)
{
    if (!p) return ERR;
    p->cb_conflict = cb;
    return OK;
}
EXPORT int esplusplayer_set_ready_to_prepare_cb(player *p, void *cb)
{
    if (!p) return ERR;
    p->cb_ready = cb;
    return OK;
}
EXPORT int esplusplayer_set_prepare_async_done_cb(player *p, void *cb)
{
    if (!p) return ERR;
    p->cb_prepared = cb;
    return OK;
}
EXPORT int esplusplayer_set_ready_to_seek_cb(player *p, void *cb)
{
    if (!p) return ERR;
    p->cb_ready_seek = cb;
    return OK;
}
EXPORT int esplusplayer_set_seek_done_cb(player *p, void *cb)
{
    if (!p) return ERR;
    p->cb_seek_done = cb;
    return OK;
}

#else

EXPORT int esplusplayer_set_error_cb(player *p, void *cb, void *ud)
{
    if (!p) return ERR;
    p->cb_error = cb;
    p->ud_error = ud;
    return OK;
}
EXPORT int esplusplayer_set_buffer_status_cb(player *p, void *cb, void *ud)
{
    if (!p) return ERR;
    p->cb_buffer = cb;
    p->ud_buffer = ud;
    return OK;
}
EXPORT int esplusplayer_set_eos_cb(player *p, void *cb, void *ud)
{
    if (!p) return ERR;
    p->cb_eos = cb;
    p->ud_eos = ud;
    return OK;
}
EXPORT int esplusplayer_set_resource_conflicted_cb(player *p, void *cb, void *ud)
{
    if (!p) return ERR;
    p->cb_conflict = cb;
    p->ud_conflict = ud;
    return OK;
}
EXPORT int esplusplayer_set_ready_to_prepare_cb(player *p, void *cb, void *ud)
{
    if (!p) return ERR;
    p->cb_ready = cb;
    p->ud_ready = ud;
    return OK;
}
EXPORT int esplusplayer_set_prepare_async_done_cb(player *p, void *cb, void *ud)
{
    if (!p) return ERR;
    p->cb_prepared = cb;
    p->ud_prepared = ud;
    return OK;
}
EXPORT int esplusplayer_set_ready_to_seek_cb(player *p, void *cb, void *ud)
{
    if (!p) return ERR;
    p->cb_ready_seek = cb;
    p->ud_ready_seek = ud;
    return OK;
}
EXPORT int esplusplayer_set_seek_done_cb(player *p, void *cb, void *ud)
{
    if (!p) return ERR;
    p->cb_seek_done = cb;
    p->ud_seek_done = ud;
    return OK;
}

EXPORT int esplusplayer_get_size_of_esplusplayer_es_packet(void)
{
    return (int)sizeof(es_packet);
}
EXPORT int esplusplayer_get_size_of_esplusplayer_video_stream_info(void)
{
    return (int)sizeof(video_info);
}
EXPORT int esplusplayer_get_size_of_esplusplayer_audio_stream_info(void)
{
    return (int)sizeof(audio_info);
}

#endif
