/* A test tool, started by /cmd/planes: which picture the display has on each
 * of its planes, refresh by refresh, and the planes' properties. It only
 * reads. It tells a picture lost by the TV's window system from one lost
 * later, in the picture chip. */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <fcntl.h>
#include <pthread.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <sys/ioctl.h>
#include <time.h>
#include <unistd.h>

#define SAY(...) (fprintf(stderr, "planes: " __VA_ARGS__), fputc('\n', stderr))
#define MOST 12

/* From libdrm's xf86drmMode.h. */
struct plane_list { uint32_t count, *ids; };
struct plane { uint32_t formats, *format, id, crtc, fb, crtc_x, crtc_y, x, y, possible, gamma; };
struct props { uint32_t count, *ids; uint64_t *values; };
struct prop { uint32_t id, flags; char name[32]; };
struct blob { uint32_t id, length; void *data; };

static struct {
    struct plane_list *(*list)(int);
    void (*free_list)(struct plane_list *);
    struct plane *(*plane)(int, uint32_t);
    void (*free_plane)(struct plane *);
    struct props *(*props)(int, uint32_t, uint32_t);
    void (*free_props)(struct props *);
    struct prop *(*prop)(int, uint32_t);
    void (*free_prop)(struct prop *);
    struct blob *(*blob)(int, uint32_t);
    void (*free_blob)(struct blob *);
    int (*cap)(int, uint64_t, uint64_t);
} D;
static volatile int busy;
extern _Atomic int fluxa_read_marks; /* in video_path.c */

static void properties(int card, uint32_t id, uint32_t kind, const char *what)
{
    struct props *all = D.props(card, id, kind);
    if (!all) {
        SAY("%s %u: no properties", what, id);
        return;
    }
    for (uint32_t i = 0; i < all->count; i++) {
        struct prop *p = D.prop(card, all->ids[i]);
        if (!p)
            continue;
        char data[420] = "";
        if ((p->flags & 16) && all->values[i]) {
            struct blob *b = D.blob(card, (uint32_t)all->values[i]);
            if (b) {
                size_t at = snprintf(data, sizeof data, " %u bytes:", b->length);
                for (uint32_t k = 0; k + 4 <= b->length && at < sizeof data - 14; k += 4) {
                    int32_t v;
                    memcpy(&v, (char *)b->data + k, 4);
                    at += snprintf(data + at, sizeof data - at, " %d", v);
                }
                D.free_blob(b);
            }
        }
        SAY("%s %u %.32s = 0x%llx%s", what, id, p->name, (unsigned long long)all->values[i], data);
        D.free_prop(p);
    }
    D.free_props(all);
}

struct seen { uint32_t id, fb, since, order[8]; int changes, gaps[7], known, told, last, lost, gap_before, out_of_turn; };

static void *watch(void *unused)
{
    pthread_setname_np(pthread_self(), "plane-watch");
    void *lib = dlopen("libdrm.so.2", RTLD_NOW);
    static const char *const names[] = {
        "drmModeGetPlaneResources", "drmModeFreePlaneResources", "drmModeGetPlane", "drmModeFreePlane",
        "drmModeObjectGetProperties", "drmModeFreeObjectProperties", "drmModeGetProperty",
        "drmModeFreeProperty", "drmModeGetPropertyBlob", "drmModeFreePropertyBlob", "drmSetClientCap",
    };
    int missing = !lib;
    for (unsigned i = 0; lib && i < sizeof names / sizeof *names; i++) {
        void *f = dlsym(lib, names[i]);
        missing += !f;
        memcpy((char *)&D + i * sizeof f, &f, sizeof f);
    }
    int card = open("/dev/dri/card0", O_RDWR | O_CLOEXEC);
    if (missing || card < 0) {
        SAY("not possible (%d missing, card %d)", missing, card);
        goto end;
    }
    SAY("all planes %d, atomic %d", D.cap(card, 2, 1), D.cap(card, 3, 1));
    struct seen planes[MOST];
    memset(planes, 0, sizeof planes);
    int count = 0;
    uint32_t crtcs[4] = { 0 };
    struct plane_list *list = D.list(card);
    for (uint32_t i = 0; list && i < list->count && count < MOST; i++) {
        struct plane *p = D.plane(card, list->ids[i]);
        if (!p)
            continue;
        SAY("plane %u: crtc %u picture %u at %u,%u", p->id, p->crtc, p->fb, p->crtc_x, p->crtc_y);
        if (p->fb || p->crtc) {
            properties(card, p->id, 0xeeeeeeee, "plane");
            if (p->fb)
                properties(card, p->fb, 0xfbfbfbfb, "picture");
            for (int c = 0; c < 4 && p->crtc; c++) {
                if (crtcs[c] == p->crtc)
                    break;
                if (!crtcs[c]) {
                    crtcs[c] = p->crtc;
                    properties(card, p->crtc, 0xcccccccc, "crtc");
                    break;
                }
            }
        }
        planes[count++].id = p->id;
        D.free_plane(p);
    }
    if (list)
        D.free_list(list);
    fluxa_read_marks = 1;
    /* 30 s: at each refresh, the picture on each plane. */
    uint32_t start = 0, last = 0, missed = 0, late_looks = 0;
    for (;;) {
        struct { uint32_t kind, sequence; long seconds, micros; } wait = { 1, 1, 0, 0 };
        if (ioctl(card, (3u << 30) | (sizeof wait << 16) | ('d' << 8) | 0x3a, &wait))
            break;
        if (!start)
            start = last = wait.sequence;
        missed += wait.sequence - last > 1;
        last = wait.sequence;
        /* Look between two refreshes, when the change has settled. */
        usleep(2000);
        /* Woken late, it would see the next picture, handed over but not shown yet, and
         * take it for one that came early. The next look has it right. */
        struct timespec t;
        clock_gettime(CLOCK_MONOTONIC, &t);
        long long after = (t.tv_sec - (long long)wait.seconds) * 1000000 + t.tv_nsec / 1000 - wait.micros;
        if (after > 5000 && after < 1000000) {
            late_looks++;
            continue;
        }
        for (int i = 0; i < count; i++) {
            struct seen *s = &planes[i];
            struct plane *p = D.plane(card, s->id);
            if (!p)
                continue;
            uint32_t fb = p->fb;
            D.free_plane(p);
            if (fb == s->fb)
                continue;
            int gap = s->since ? (int)(last - s->since) : 0;
            if (s->since)
                s->gaps[gap > 6 ? 6 : gap]++;
            /* Buffers are used in turn; learn the turn, then tell a jump. */
            int at = -1;
            for (int k = 0; k < s->known; k++)
                if (s->order[k] == fb)
                    at = k;
            if (at < 0 && s->known < 8)
                s->order[at = s->known++] = fb;
            s->changes++;
            /* 24 pictures a second stay 2 and 3 refreshes in turn. One that comes a
             * refresh late can turn 2 3 2 3 into 2 3 3 2: only the order shows it. */
            int turn = s->gap_before && (gap == 2 || gap == 3) && gap == s->gap_before;
            s->out_of_turn += turn;
            if ((gap > 3 || gap == 1 || turn) && s->told++ < 25)
                SAY("plane %u: refresh %u, picture %d after %d refreshes (before: %d)%s", s->id, last - start, at,
                    gap, s->last, turn ? ", out of turn" : "");
            s->gap_before = gap;
            s->last = at;
            s->fb = fb;
            s->since = last;
        }
        if (last - start >= 1800)
            break;
    }
    for (int i = 0; i < count; i++)
        if (planes[i].changes)
            SAY("plane %u: %d changes in %u refreshes, %d pictures in turn | refreshes each 1/2/3/4/5/6+: "
                "%d/%d/%d/%d/%d/%d | %d out of turn | %u refreshes not looked at, %u looks came too late", planes[i].id, planes[i].changes, last - start,
                planes[i].known, planes[i].gaps[1], planes[i].gaps[2], planes[i].gaps[3], planes[i].gaps[4],
                planes[i].gaps[5], planes[i].gaps[6], planes[i].out_of_turn, missed, late_looks);
    SAY("done");
end:
    fluxa_read_marks = 0;
    if (card >= 0)
        close(card);
    busy = 0;
    return NULL;
}

void fluxa_plane_watch(void)
{
    pthread_t thread;
    if (__sync_lock_test_and_set(&busy, 1))
        return;
    if (pthread_create(&thread, NULL, watch, NULL))
        busy = 0;
    else
        pthread_detach(thread);
}
