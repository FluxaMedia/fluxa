/* Pictures mpv decoded and drew itself (Hi10P), shown through the TV's own
 * video path instead of the app layer: the way Samsung's photo viewer draws,
 * with libgfx-video-output. The TV's motion processing sees them as video.
 *
 * mpv draws into shared surfaces (tbm); a thread here turns each into NV12
 * and hands it over at a fixed point of the refresh it belongs to, so 24 fps
 * keeps an even 2-3-2-3 rhythm on a 60 Hz screen.
 *
 * The setting's value "onepass" saves the second drawing: mpv draws into the
 * NV12 buffers of the library itself, and the thread only hands them over. */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <math.h>
#include <poll.h>
#include <pthread.h>
#include <sched.h>
#include <semaphore.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/eventfd.h>
#include <sys/ioctl.h>
#include <sys/syscall.h>
#include <time.h>
#include <unistd.h>

#include "chip.h"

#define SAY(...) (fprintf(stderr, "video path: " __VA_ARGS__), fputc('\n', stderr))
#define IMAGES 5
#define BUFFERS 4
#define FORMAT_AR24 0x34325241
#define NATIVE_SURFACE_TIZEN 0x32A1
/* How far into its refresh a picture is handed over; settable for tests. The
 * window system takes a picture a refresh too early or too late when it comes
 * near the edge: of 721 pictures 11 went wrong at 1 ms, 4 to 6 at 4 ms, 0 to 1
 * at 8 ms and 5 to 6 at 12 ms. */
static _Atomic int64_t into_refresh = 8000000;

typedef void *(*fn_p)();
typedef int (*fn_i)();
enum { FREE, DRAWING, QUEUED, READING };

static struct {
    pthread_t thread;
    pthread_mutex_t lock;
    int running, wake, w, h, fps_x100;
    volatile int stop, state; /* state: 0 opening, 1 open, -1 failed */
    unsigned parent;
    int64_t lead;
    void *image[IMAGES];
    int use[IMAGES];
    int64_t due[IMAGES];
    int queue[IMAGES], queued;
    void *tbm;
    /* One pass: `use`, `due` and `queue` are about these instead. */
    int direct, count, next, pattern;
    void *buffer[BUFFERS];
    volatile unsigned char *held; /* every 12 bytes: the TV still has it */
    _Atomic int refused;          /* times mpv found none free */
} P = { .lock = PTHREAD_MUTEX_INITIALIZER, .wake = -1 };

static int64_t now_ns(void)
{
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return t.tv_sec * 1000000000LL + t.tv_nsec;
}

static void *open_lib(const char *name, int flags)
{
    void *lib = dlopen(name, RTLD_NOW | flags);
    if (!lib)
        SAY("%s", dlerror());
    return lib;
}

static void *find(void *lib, const char *name, int *missing)
{
    void *function = lib ? dlsym(lib, name) : NULL;
    if (!function) {
        SAY("%s is missing", name);
        *missing = 1;
    }
    return function;
}

static _Atomic double measured; /* the screen's refreshes a second, 0 until known */

/* The latest refresh of the screen, from the display driver. */
struct screen { int card; uint32_t from; int64_t from_at; double period; };

static int refresh(struct screen *s, uint32_t *number, int64_t *at)
{
    struct { uint32_t kind, sequence; long seconds, micros; } wait = { 1, 0, 0, 0 };
    if (s->card < 0 ||
        ioctl(s->card, (3u << 30) | (sizeof wait << 16) | ('d' << 8) | 0x3a, &wait))
        return 0;
    *number = wait.sequence;
    *at = wait.seconds * 1000000000LL + wait.micros * 1000LL;
    uint32_t passed = *number - s->from;
    if (!s->from || passed > 1200) {
        s->from = *number;
        s->from_at = *at;
    } else if (passed >= 30) {
        double period = (double)(*at - s->from_at) / passed;
        if (period > 6e6 && period < 45e6)
            s->period = period;
        if (passed >= 180)
            measured = 1e9 / s->period;
    }
    return 1;
}

/* Which refresh each picture belongs to. The due times jitter by a few ms, so
 * they only steer a steady count, kept away from the edges of a refresh. */
struct pace { double at, step, bias; int64_t due; int settled, odd; uint32_t slot; int began;
              double raw, off; /* the last step, and how far the due time was from the count */
              int away; /* due times in a row that were far from it */ };

static uint32_t place(struct pace *p, int64_t due, int64_t lead, uint32_t number, int64_t shown,
                      double period)
{
    double ideal = (double)(due - lead - shown) / period; /* from `number` */
    double step = p->began ? (double)(due - p->due) / period : 0;
    double at = p->at - (double)number; /* where the last one was, from `number` */
    if (!p->began || step < 0.3 || step > 20) {
        memset(p, 0, sizeof *p);
        at = ideal;
    } else {
        int usual = p->step && fabs(step - p->step) < 0.5;
        if (usual) {
            p->step += (step - p->step) / 32;
            p->odd = 0;
        } else if (!p->step || ++p->odd == 4) {
            /* The first step after a start can span lost pictures. */
            p->step = step;
            p->odd = 0;
        }
        /* A single due time can be most of a refresh off and the next one right
         * again, so the count goes on in whole pictures; it only moves when
         * three in a row say so. */
        double pictures = round(step / p->step);
        at += p->step * (pictures < 1 ? 1 : pictures);
        p->raw = step;
        p->off = ideal - at;
        p->away = fabs(p->off) > 0.75 ? p->away + 1 : 0;
        if (p->away >= 3 || fabs(p->off) > 1.5) {
            at = ideal;
            p->away = 0;
        } else if (!p->away)
            at += p->off / 32;
    }
    p->began = 1;
    p->due = due;
    p->at = at + (double)number;
    /* Two and a half refreshes fall on two places half a refresh apart, a whole
     * number of them on one. */
    double grid = fabs(p->step - 2.5) < 0.05 ? 0.5 : fabs(p->step - round(p->step)) < 0.02 ? 1 : 0;
    if (grid > 0) {
        double where = p->at + p->bias, room = where - floor(where / grid) * grid;
        if (!p->settled || fabs(room - grid / 2) > grid * 0.4) {
            p->bias = grid / 2 - (p->at - floor(p->at / grid) * grid);
            p->settled = 1;
        }
    } else {
        p->settled = 0;
        p->bias = 0;
    }
    return (uint32_t)(int64_t)floor(p->at + p->bias);
}

/* Wayland messages. Those for the graphics driver come over the same
 * connection, so reading must never wait for one of ours. */
static struct {
    void *display;
    int fd;
    int (*prepare)(void *), (*read)(void *), (*pending)(void *), (*flush)(void *);
    void (*cancel)(void *);
} W;

/* Until `until`, or until a picture is queued if `wakes`. */
static void pump(int64_t until, int wakes)
{
    for (;;) {
        while (W.prepare(W.display))
            W.pending(W.display);
        W.flush(W.display);
        int64_t left = until - now_ns();
        struct pollfd wait[2] = { { W.fd, POLLIN, 0 }, { P.wake, POLLIN, 0 } };
        poll(wait, wakes ? 2 : 1, left > 1500000 ? (int)((left - 500000) / 1000000) : 0);
        if (wait[0].revents & POLLIN)
            W.read(W.display);
        else
            W.cancel(W.display);
        W.pending(W.display);
        if (wakes && (wait[1].revents & POLLIN)) {
            uint64_t count;
            (void)!read(P.wake, &count, sizeof count);
            return;
        }
        if (until - now_ns() <= 1500000)
            break;
    }
}

static void sleep_until(int64_t at)
{
    struct timespec until = { at / 1000000000LL, at % 1000000000LL };
    clock_nanosleep(CLOCK_MONOTONIC, TIMER_ABSTIME, &until, NULL);
}

/* Ten seconds of pictures: refreshes from one to the next, as handed over and
 * as the TV's window system picked them up. */
static struct {
    int pictures, late, given[6], taken[6], slow, told;
    int64_t since, worst;
    uint32_t taken_at;
    int held, short_of; /* drawn into a buffer the TV still had; none was free in time */
    int overslept; /* handed over more than 1.5 ms after the planned moment */
    int64_t woke; /* the worst of them */
} S;
static double period_ms = 16.68;
static void (*destroy_proxy)(void *);
static int64_t given_at[32];

static void picked_up(void *data, void *callback, uint32_t time)
{
    destroy_proxy(callback);
    int64_t after = (int32_t)(time - (uint32_t)(*(int64_t *)data / 1000000));
    if (S.taken_at) {
        int gap = (int)lround((uint32_t)(time - S.taken_at) / period_ms);
        S.taken[gap < 0 ? 0 : gap > 5 ? 5 : gap]++;
    }
    S.taken_at = time;
    S.slow += after > 12;
    if (after > 12 && S.told++ < 12)
        SAY("a picture was picked up %lld ms after it was handed over", (long long)after);
    if (after > S.worst && after < 5000)
        S.worst = after;
}
static void (*const on_pick_up[])(void *, void *, uint32_t) = { picked_up };

static void report(double step)
{
    int64_t now = now_ns();
    if (!S.since)
        S.since = now;
    if (now - S.since < 10000000000LL)
        return;
    SAY("10s: %d pictures, %d late | refreshes each, given 1/2/3/4/5+: %d/%d/%d/%d/%d, picked up "
        "0/1/2/3/4/5+: %d/%d/%d/%d/%d/%d | %d picked up over 12 ms late, worst %lld ms | %.3f refreshes "
        "a picture, %.2f Hz | handed over %.1f ms into the refresh | %d drawn over a buffer in use, "
        "%d times none free | handed over up to %.1f ms after the planned moment, %d times over 1.5 ms",
        S.pictures, S.late, S.given[1], S.given[2], S.given[3], S.given[4], S.given[5], S.taken[0],
        S.taken[1], S.taken[2], S.taken[3], S.taken[4], S.taken[5], S.slow, (long long)S.worst, step,
        1000 / period_ms, into_refresh / 1e6, S.held, S.short_of, S.woke / 1e6, S.overslept);
    int refused = atomic_exchange(&P.refused, 0);
    if (P.direct)
        SAY("one pass: mpv found no free buffer %d times (it asks again after 4 ms)", refused);
    uint32_t taken_at = S.taken_at;
    memset(&S, 0, sizeof S);
    S.taken_at = taken_at;
    S.since = now;
}

static const char VERTEX[] =
    "#version 300 es\n"
    "out vec2 at;\n"
    "void main() {\n"
    "  vec2 p = vec2(float((gl_VertexID << 1) & 2), float(gl_VertexID & 2));\n"
    "  at = vec2(p.x, 1.0 - p.y);\n"
    "  gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0);\n"
    "}\n";
/* The surface is NV12: red, green and blue of the output are Y, U and V. */
static const char FRAGMENT[] =
    "#version 300 es\n"
    "precision highp float;\n"
    "uniform sampler2D picture;\n"
    "in vec2 at;\n"
    "out vec4 yuv;\n"
    "void main() {\n"
    "  vec3 c = texture(picture, at).rgb;\n"
    "  float y = dot(c, vec3(0.2126, 0.7152, 0.0722));\n"
    "  float noise = fract(52.9829189 * fract(dot(gl_FragCoord.xy, vec2(0.06711056, 0.00583715)))) - 0.5;\n"
    "  vec3 o = vec3(16.0 + 219.0 * y, 128.0 + 224.0 * (c.b - y) / 1.8556, 128.0 + 224.0 * (c.r - y) / 1.5748);\n"
    "  yuv = vec4((o + vec3(noise, 0.0, 0.0)) / 255.0, 1.0);\n"
    "}\n";

static fn_p proc;
#define GL(result, name, ...) ((result (*)(__VA_ARGS__))proc("gl" #name))

static unsigned shader(unsigned kind, const char *source)
{
    unsigned made = GL(unsigned, CreateShader, unsigned)(kind);
    GL(void, ShaderSource, unsigned, int, const char **, const int *)(made, 1, &source, NULL);
    GL(void, CompileShader, unsigned)(made);
    int ok = 0;
    GL(void, GetShaderiv, unsigned, unsigned, int *)(made, 0x8B81, &ok);
    if (!ok) {
        char text[300] = "";
        GL(void, GetShaderInfoLog, unsigned, int, int *, char *)(made, sizeof text, NULL, text);
        SAY("shader: %s", text);
    }
    return ok ? made : 0;
}

static int conflict(int handle, int type, void *request, void *data)
{
    SAY("the TV wants its video path back");
    P.stop = 1;
    return 1;
}

static void show_pictures(void *gfx, void *egl);

/* Tells the TV's picture chip what is coming, size and frame rate, as the TV's
 * own player does for each video, and that it ended. Without it the chip has
 * to guess that 60 refreshes a second carry film. The values are those its
 * player sends for a 1080p H.264 file (recorded on an S95C, 22 December 2026).
 * On a thread of its own: the TV's service can take seconds to answer. */
static struct {
    pthread_t thread;
    sem_t said, end;
    int running, fps_x100;
} A;

static void *announce(void *unused)
{
    enum { SOURCE = 0xc0000, SCALER = 0 };
    pthread_setname_np(pthread_self(), "video-announce");
    int missing = 0;
    void *avoc = open_lib("libavoc.so", RTLD_LOCAL);
    int (*start)(int, int, int) = find(avoc, "avoc_video_start", &missing);
    int (*before)(int, const void *, int) = find(avoc, "avoc_set_pre_resolution_v21", &missing);
    int (*set)(int, const void *, int) = find(avoc, "avoc_set_resolution_v21", &missing);
    int (*stop)(int, int, int) = find(avoc, "avoc_video_stop", &missing);
    int started = -1;
    if (!missing) {
        int32_t about[34] = { 0 }; /* avoc_tpt_resolution_s */
        about[0] = P.w;
        about[1] = P.h;
        about[3] = A.fps_x100;
        about[4] = 1; /* progressive */
        about[8] = 9000;
        about[10] = 0x10008;
        about[11] = 3;
        about[12] = 1;
        about[20] = P.w;
        about[21] = P.h;
        about[24] = 0xc0007;
        about[29] = (int32_t)P.parent;
        int64_t from = now_ns();
        started = start(0, SOURCE, SCALER);
        int first = before(SOURCE, about, SCALER), second = set(SOURCE, about, SCALER);
        SAY("told the TV %dx%d at %.2f fps (%d, %d, %d) in %lld ms", P.w, P.h, A.fps_x100 / 100.0,
            started, first, second, (long long)(now_ns() - from) / 1000000);
    }
    sem_post(&A.said);
    while (sem_wait(&A.end) && errno == EINTR)
        ;
    if (!started)
        SAY("told the TV it ended (%d)", stop(0, SOURCE, SCALER));
    sem_post(&A.said);
    return NULL;
}

/* Waits a moment for the announcement's answer; 0 if it is still out. */
static int answered(void)
{
    struct timespec until;
    clock_gettime(CLOCK_REALTIME, &until);
    until.tv_sec += 1;
    int late;
    while ((late = sem_timedwait(&A.said, &until)) && errno == EINTR)
        ;
    return !late;
}

static void announce_start(int fps_x100)
{
    if (fps_x100 < 1000 || fps_x100 > 6100 || A.running) {
        SAY("frame rate not told to the TV (%d%s)", fps_x100, A.running ? ", last one still out" : "");
        return;
    }
    A.fps_x100 = fps_x100;
    sem_init(&A.said, 0, 0);
    sem_init(&A.end, 0, 0);
    if (pthread_create(&A.thread, NULL, announce, NULL))
        return;
    A.running = 1;
    if (!answered())
        SAY("the TV has not answered yet");
}

static void announce_end(void)
{
    if (!A.running)
        return;
    sem_post(&A.end);
    /* If the first answer was late, its post is still there: wait again. */
    if (answered() && !pthread_tryjoin_np(A.thread, NULL)) {
        A.running = 0;
        return;
    }
    answered();
    if (!pthread_tryjoin_np(A.thread, NULL))
        A.running = 0;
}

/* This thread only waits and hands over, but at a precise moment: 14 ms into a
 * refresh there are 2.7 ms left, and among busy threads it woke up to 5.4 ms
 * late, which showed the picture one refresh late. Tizen's CPU boosting makes it
 * a real-time thread without a privilege. */
struct threads { int pid, *tid, count; };

static void *boosting;

static void precise(int on)
{
    int tid = (int)syscall(SYS_gettid);
    struct threads me = { getpid(), &tid, 1 };
    if (!boosting)
        boosting = dlopen("libcapi-system-resource.so.1", RTLD_NOW);
    int (*set)(struct threads, int, int, int) = NULL;
    int (*clear)(struct threads) = NULL;
    if (boosting) {
        *(void **)&set = dlsym(boosting, "resource_set_cpu_boosting");
        *(void **)&clear = dlsym(boosting, "resource_clear_cpu_boosting");
    }
    if (!set || !clear) {
        if (on)
            SAY("no real-time priority: boosting is not available");
        return;
    }
    if (!on) {
        clear(me);
        return;
    }
    int result = set(me, 1, 0, -1);
    /* The TV applies it a little later; the lines about late pictures say what holds. */
    SAY("real-time priority -> %d", result);
}

static void *run(void *unused)
{
    pthread_setname_np(pthread_self(), "video-path");
    precise(1);
    /* libgfx-video-output uses this one without naming it. */
    dlopen("libxdg-shell-unstable-v6-client.so.0", RTLD_NOW | RTLD_GLOBAL);
    void *rm = open_lib("libtv-resource-manager.so.1", RTLD_LOCAL);
    void *gfx = open_lib("libgfx-video-output.so.0", RTLD_LOCAL);
    void *egl = open_lib("libEGL.so.1", RTLD_LOCAL);
    int missing = 0, handle = 0, registered = -1, allocated = -1;
    fn_i sign_up = find(rm, "rm_register", &missing), leave = find(rm, "rm_unregister", &missing);
    fn_i take = find(rm, "rm_allocate_resources", &missing);
    fn_i give = find(rm, "rm_deallocate_resources", &missing);
    int (*init)(unsigned, int, unsigned, unsigned) = find(gfx, "Gfx_Videooutput_Initialize", &missing);
    fn_i finish = find(gfx, "Gfx_Videooutput_Finalize", &missing);
    static int32_t request[64], given[512];
    memset(request, 0, sizeof request);
    memset(given, 0, sizeof given);
    if (!missing) {
        registered = sign_up(conflict, NULL, &handle, NULL);
        /* One main video scaler, as the photo viewer asks for it. */
        request[0] = 1;
        request[1] = 7;
        request[21] = 2;
        if (!registered)
            allocated = take(handle, request, given);
    }
    int opened = -1;
    if (!allocated) {
        /* The library points EGL at its own platform for the whole process. */
        const char *platform = getenv("EGL_PLATFORM");
        char *before = platform ? strdup(platform) : NULL;
        opened = init(P.parent, given[1], P.w, P.h);
        if (before)
            setenv("EGL_PLATFORM", before, 1);
        else
            unsetenv("EGL_PLATFORM");
        free(before);
    }
    SAY("registered %d, scaler %d (id %d), opened %d on window %u", registered, allocated, given[1],
        opened, P.parent);
    if (!opened) {
        announce_start(P.fps_x100);
        show_pictures(gfx, egl);
        announce_end();
        finish();
        fluxa_chip_close();
    }
    if (P.state >= 0)
        P.state = -1;
    if (!allocated) {
        memset(request, 0, sizeof request);
        request[0] = 1;
        request[1] = given[1];
        give(handle, request);
    }
    if (!registered)
        leave(handle);
    precise(0);
    SAY("closed");
    return NULL;
}

static _Atomic int rate_wanted; /* x100, for tests; 0: the film's */

/* For tests: a clip with a white box that moves one step (1/24 of the width)
 * per picture along the bottom, and a second one above it that counts its
 * rounds. Reading them from the pictures as mpv drew them shows whether one
 * was sent twice or left out. Runs while /cmd/planes watches. */
_Atomic int fluxa_read_marks;
static struct { unsigned frame; int last, pictures, twice, jumped, told, unread; } M;

static int box(int y)
{
    static uint8_t row[4096 * 4];
    if (P.w > 4096)
        return -1;
    GL(void, ReadPixels, int, int, int, int, unsigned, unsigned, void *)(0, y, P.w, 1, 0x1908, 0x1401, row);
    int from = -1, to = -1, lit = 0;
    for (int x = 0; x < P.w; x++)
        if (row[x * 4 + 1] > 150) {
            from = from < 0 ? x : from;
            to = x;
            lit++;
        }
    int step = P.w / 24;
    if (lit < step / 2 || lit > step * 3 / 2 || to - from > step * 3 / 2)
        return -1;
    return (from + to) / 2 / step;
}

static void read_marks(unsigned texture)
{
    if (!fluxa_read_marks) {
        if (M.pictures)
            SAY("marks: %d pictures read, %d sent twice, %d left out, %d unreadable", M.pictures, M.twice,
                M.jumped, M.unread);
        unsigned kept = M.frame;
        memset(&M, 0, sizeof M);
        M.frame = kept;
        M.last = -1;
        return;
    }
    if (!M.frame)
        GL(void, GenFramebuffers, int, unsigned *)(1, &M.frame);
    GL(void, BindFramebuffer, unsigned, unsigned)(0x8CA8, M.frame);
    GL(void, FramebufferTexture2D, unsigned, unsigned, unsigned, unsigned, int)(0x8CA8, 0x8CE0, 0x0DE1, texture, 0);
    /* The picture may be stored either way up. */
    int one = box(60), round = box(180);
    if (one < 0 && round < 0) {
        one = box(P.h - 60);
        round = box(P.h - 180);
    }
    GL(void, BindFramebuffer, unsigned, unsigned)(0x8CA8, 0);
    if (one < 0 || round < 0) {
        M.unread++; /* one box in 24 steps may stand outside the picture */
        M.last = M.last < 0 ? -1 : (M.last + 1) % 336;
        return;
    }
    int number = (round * 24 + one) % 336;
    if (M.last >= 0) {
        int by = (number - M.last + 336) % 336;
        M.twice += by == 0;
        M.jumped += by > 1 && by < 300 ? by - 1 : 0;
        if (by != 1 && M.told++ < 12)
            SAY("marks: picture %d after %d", number, M.last);
    }
    M.last = number;
    M.pictures++;
}

/* The library attaches a block about the picture to each buffer (600 bytes,
 * the TV's video-mm-control writes it) and puts half the screen's rate in it:
 * the display took every film for 30 fps, where the TV's own player says
 * 23.97. Put the video's rate there before the first picture goes out. */
static void tell_buffers(char *wayland, int count, int fps_x100)
{
    enum { WORDS = 150, KIND = 0, RATE = 7, BUFFER = 12, MAGIC = 149 };
    if (fps_x100 < 2300 || (fps_x100 > 3000 && fps_x100 != rate_wanted))
        return;
    int told = 0, was = 0;
    for (int i = 0; i < count && i < 4; i++) {
        volatile int32_t *about = *(volatile int32_t **)(wayland + 160 + 24 * i);
        if (!about || about[KIND] != 9 || about[MAGIC] != 0x1234abcd || about[BUFFER] != i) {
            SAY("buffer %d: its block looks different, left alone", i);
            continue;
        }
        was = about[RATE];
        about[RATE] = fps_x100;
        told++;
    }
    /* The block may sit in the CPU's cache while the display reads memory:
     * push it out by filling the cache with something else. */
    size_t size = 8 << 20;
    char *fill = malloc(size);
    if (fill) {
        memset(fill, 1, size);
        __asm__ volatile("" : : "r"(fill) : "memory");
        free(fill);
    }
    SAY("%d buffers now say %.2f fps, said %.2f", told, fps_x100 / 100.0, was / 100.0);
}

/* One pass: gives mpv the buffers the library made for its window (a tbm
 * surface queue: +4 of its EGL data, the surfaces from +24, by buffer number).
 * EGL draws one picture before, a test pattern: it shows that mpv sees the
 * buffers as EGL does, and how the two average the colour of 2x2 pixels. EGL
 * is not used after that. */
static const char PATTERN[] =
    "#version 300 es\n"
    "precision highp float;\n"
    "out vec4 yuv;\n"
    "void main() {\n"
    "  vec2 odd = mod(floor(gl_FragCoord.xy), 2.0);\n"
    "  yuv = vec4(100.0, 64.0 + 128.0 * odd.x, 64.0 + 128.0 * odd.y, 255.0) / 255.0;\n"
    "}\n";

static void keep_buffer(int buffer)
{
    (void)buffer; /* the library would put it back into its queue */
}

static int own_buffers(char *egl_data, char *wayland, int count, void *dpy, void *surface, fn_i swap,
                       fn_i buffer_index)
{
    int missing = 0;
    int (*can_dequeue)(void *, int) = find(P.tbm, "tbm_surface_queue_can_dequeue", &missing);
    int (*dequeue)(void *, void **) = find(P.tbm, "tbm_surface_queue_dequeue", &missing);
    int (*width)(void *) = find(P.tbm, "tbm_surface_get_width", &missing);
    int (*height)(void *) = find(P.tbm, "tbm_surface_get_height", &missing);
    void (*ref)(void *) = find(P.tbm, "tbm_surface_internal_ref", &missing);
    if (missing || count < 3 || count > BUFFERS) {
        SAY("one pass: not possible, %d buffers", count);
        return 0;
    }
    unsigned program = GL(unsigned, CreateProgram, void)();
    unsigned v = shader(0x8B31, VERTEX), f = shader(0x8B30, PATTERN);
    P.pattern = -1;
    if (v && f) {
        GL(void, AttachShader, unsigned, unsigned)(program, v);
        GL(void, AttachShader, unsigned, unsigned)(program, f);
        GL(void, LinkProgram, unsigned)(program);
        GL(void, UseProgram, unsigned)(program);
        GL(void, Viewport, int, int, int, int)(0, 0, P.w, P.h);
        GL(void, DrawArrays, unsigned, int, int)(4, 0, 3);
        if (swap(dpy, surface)) {
            GL(void, Finish, void)();
            P.pattern = buffer_index(egl_data);
        }
        GL(void, UseProgram, unsigned)(0);
    }
    GL(void, DeleteProgram, unsigned)(program);
    if (P.pattern < 0 || P.pattern >= count) {
        SAY("one pass: no test picture (%d)", P.pattern);
        return 0;
    }
    /* A buffer is made the first time it is taken from the queue. */
    void *queue = *(void **)(egl_data + 4), **made = (void **)(egl_data + 24);
    for (int tries = 0; tries < count; tries++) {
        int all = 1;
        for (int i = 0; i < count; i++)
            all &= made[i] != NULL;
        void *one = NULL;
        if (all || !can_dequeue(queue, 0) || dequeue(queue, &one) || !one)
            break;
    }
    for (int i = 0; i < count; i++) {
        int w = made[i] ? width(made[i]) : 0, h = made[i] ? height(made[i]) : 0;
        if (w < P.w || h < P.h || !*(void **)(wayland + 84 + 12 * i)) {
            SAY("one pass: buffer %d not usable (%dx%d)", i, w, h);
            return 0;
        }
    }
    pthread_mutex_lock(&P.lock);
    for (int i = 0; i < count; i++) {
        /* Past the library's end: mpv may still be drawing into it. */
        ref(made[i]);
        P.buffer[i] = made[i];
    }
    P.held = (volatile unsigned char *)wayland + 88;
    P.count = count;
    pthread_mutex_unlock(&P.lock);
    SAY("one pass: mpv draws into the TV's %d buffers, %dx%d", count, width(made[0]), height(made[0]));
    return 1;
}

/* The library is about to free them: no more for mpv, and wait for the one it
 * is drawing. */
static void disown_buffers(void)
{
    for (int tries = 0; tries < 150; tries++) {
        int drawing = 0;
        pthread_mutex_lock(&P.lock);
        P.count = 0;
        P.held = NULL;
        for (int i = 0; i < BUFFERS; i++)
            drawing |= P.use[i] == DRAWING;
        pthread_mutex_unlock(&P.lock);
        if (!drawing)
            return;
        usleep(2000);
    }
    SAY("one pass: mpv still draws");
}

static void show_pictures(void *gfx, void *egl)
{
    int missing = 0;
    void *client = open_lib("libwayland-client.so.0", RTLD_LOCAL);
    proc = find(egl, "eglGetProcAddress", &missing);
    fn_i swap = find(egl, "eglSwapBuffers", &missing);
    fn_i egl_data_of = find(gfx, "Gfx_Videooutput_Get_EGLData", &missing);
    fn_i crop = find(gfx, "Gfx_Videooutput_Set_Crop_Size", &missing);
    fn_i geometry = find(gfx, "Gfx_Videooutput_Set_Geometry", &missing);
    fn_i mute = find(gfx, "Gfx_Videooutput_Set_Mute", &missing);
    fn_p global = find(gfx, "get_videooutput_global_data", &missing);
    fn_i buffers = find(gfx, "Gfx_Videooutput_Egl_Current_Number_of_Buffers", &missing);
    fn_i buffer_index = find(gfx, "Gfx_Videooutput_Egl_Get_Index", &missing);
    fn_i on_release = find(gfx, "Gfx_Videooutput_Wayland_Register_Release_Cb", &missing);
    void *release = find(gfx, "Gfx_Videooutput_Release_Cb", &missing);
    fn_i fd_of = find(client, "wl_display_get_fd", &missing);
    fn_i roundtrip = find(client, "wl_display_roundtrip", &missing);
    fn_i listen = find(client, "wl_proxy_add_listener", &missing);
    void (*send)(void *, unsigned, ...) = find(client, "wl_proxy_marshal", &missing);
    void *(*make)(void *, unsigned, const void *, unsigned, unsigned, ...) =
        find(client, "wl_proxy_marshal_flags", &missing);
    const void *callback_interface = find(client, "wl_callback_interface", &missing);
    destroy_proxy = find(client, "wl_proxy_destroy", &missing);
    W.prepare = find(client, "wl_display_prepare_read", &missing);
    W.read = find(client, "wl_display_read_events", &missing);
    W.pending = find(client, "wl_display_dispatch_pending", &missing);
    W.flush = find(client, "wl_display_flush", &missing);
    W.cancel = find(client, "wl_display_cancel_read", &missing);
    if (missing)
        return;
    void *surface = NULL, *dpy = NULL, *context = NULL;
    egl_data_of(&surface, &dpy, &context);
    char **data = global();
    char *egl_data = data[0], *wayland = data[1];
    W.display = *(void **)wayland;
    W.fd = fd_of(W.display);
    int count = buffers(egl_data);
    tell_buffers(wayland, count, P.fps_x100);
    on_release(wayland, release);
    /* The library counts the lines of NV12 in pairs: with the full height the
     * picture filled only the upper half of the screen. */
    crop(0, 0, P.w, P.h / 2);
    geometry(0, 0, P.w, P.h);
#define busy(i) (*(volatile unsigned char *)(wayland + 88 + 12 * (i)))
    /* The setting's value "chip": past the window system (chip.c). */
    const char *straight = getenv("FLUXA_VIDEO_CHIP");
    int chip = straight && *straight == '1' &&
               fluxa_chip_open(wayland, count, P.fps_x100, P.direct ? keep_buffer : (void (*)(int))release);
    /* Where the safest moment is depends on who takes the pictures (measured). */
    into_refresh = chip ? 14000000 : 8000000;
    if (chip)
        on_release(wayland, fluxa_chip_released);
    int direct = P.direct;
    if (direct) {
        if (!own_buffers(egl_data, wayland, count, dpy, surface, swap, buffer_index)) {
            disown_buffers();
            return;
        }
        if (!chip)
            on_release(wayland, keep_buffer);
    }

    void *(*image)(void *, void *, unsigned, void *, const int *) = (void *)proc("eglCreateImageKHR");
    fn_i destroy_image = (fn_i)proc("eglDestroyImageKHR");
    unsigned texture[IMAGES] = { 0 };
    void *images[IMAGES] = { 0 };
    GL(void, GenTextures, int, unsigned *)(IMAGES, texture);
    int ok = image != NULL && destroy_image != NULL;
    for (int i = 0; ok && !direct && i < IMAGES; i++) {
        static const int kept[] = { 0x30D2, 1, 0x3038 };
        images[i] = image(dpy, NULL, NATIVE_SURFACE_TIZEN, P.image[i], kept);
        ok = images[i] != NULL;
        if (!ok)
            break;
        GL(void, BindTexture, unsigned, unsigned)(0x0DE1, texture[i]);
        GL(void, EGLImageTargetTexture2DOES, unsigned, void *)(0x0DE1, images[i]);
        GL(void, TexParameteri, unsigned, unsigned, int)(0x0DE1, 0x2801, 0x2600);
        GL(void, TexParameteri, unsigned, unsigned, int)(0x0DE1, 0x2800, 0x2600);
        GL(void, TexParameteri, unsigned, unsigned, int)(0x0DE1, 0x2802, 0x812F);
        GL(void, TexParameteri, unsigned, unsigned, int)(0x0DE1, 0x2803, 0x812F);
    }
    unsigned program = GL(unsigned, CreateProgram, void)();
    unsigned v = shader(0x8B31, VERTEX), f = shader(0x8B30, FRAGMENT);
    int linked = 0;
    if (v && f) {
        GL(void, AttachShader, unsigned, unsigned)(program, v);
        GL(void, AttachShader, unsigned, unsigned)(program, f);
        GL(void, LinkProgram, unsigned)(program);
        GL(void, GetProgramiv, unsigned, unsigned, int *)(program, 0x8B82, &linked);
    }
    unsigned (*error)(void) = GL(unsigned, GetError, void);
    SAY("%d buffers, pictures %s, shader %s, GL error %x", count,
        direct ? "drawn once" : ok ? "shared" : "not shared",
        linked ? "ready" : "failed", error());
    if (!ok || !linked)
        goto end;
    GL(void, UseProgram, unsigned)(program);
    GL(void, Viewport, int, int, int, int)(0, 0, P.w, P.h);
    void (*bind)(unsigned, unsigned) = GL(void, BindTexture, unsigned, unsigned);
    void (*draw)(unsigned, int, int) = GL(void, DrawArrays, unsigned, int, int);
    void *(*fence)(unsigned, unsigned) = GL(void *, FenceSync, unsigned, unsigned);
    unsigned (*wait_fence)(void *, unsigned, uint64_t) = GL(unsigned, ClientWaitSync, void *, unsigned, uint64_t);
    void (*delete_fence)(void *) = GL(void, DeleteSync, void *);

    struct screen screen = { open("/dev/dri/card0", O_RDWR | O_CLOEXEC), 0, 0, 16683333 };
    struct pace pace = { 0 };
    memset(&S, 0, sizeof S);
    int first = 1, number_of = 0;
    uint32_t last_slot = 0;
    int last_gap = 0;
    P.state = 1;
    int rate_now = 0;
    M.last = -1;
    M.frame = 0;
    while (!P.stop) {
        pthread_mutex_lock(&P.lock);
        int index = -1;
        int64_t due = 0;
        if (P.queued) {
            index = P.queue[0];
            due = P.due[index];
            memmove(P.queue, P.queue + 1, --P.queued * sizeof P.queue[0]);
            P.use[index] = READING;
        }
        pthread_mutex_unlock(&P.lock);
        if (index < 0) {
            /* With both, mpv waits for buffers that only the clock frees. */
            pump(now_ns() + (chip && direct ? 3000000 : 100000000), 1);
            if (chip)
                fluxa_chip_free();
            continue;
        }
        if (rate_wanted != rate_now) {
            rate_now = rate_wanted;
            tell_buffers(wayland, count, rate_now ? rate_now : P.fps_x100);
        }
        int buffer = index;
        if (!direct) {
            /* One buffer must be free to draw into, or the swap waits for it. */
            int room = 0;
            for (int tries = 0; tries < 200 && !P.stop; tries++) {
                int used = 0;
                if (chip)
                    fluxa_chip_free();
                for (int i = 0; i < count; i++)
                    used += busy(i) != 0;
                if (used < count - 1) {
                    room = 1;
                    break;
                }
                pump(now_ns() + 1600000, 0);
            }
            S.short_of += !room;
            read_marks(texture[index]);
            bind(0x0DE1, texture[index]);
            draw(4, 0, 3);
            void *done = fence(0x9117, 0);
            /* EGL picks the buffer, not us: see whether the TV had given it back. */
            unsigned in_use = 0;
            for (int i = 0; i < count; i++)
                in_use |= (unsigned)(busy(i) != 0) << i;
            int swapped = swap(dpy, surface);
            if (done) {
                wait_fence(done, 1, 100000000);
                delete_fence(done);
            }
            pthread_mutex_lock(&P.lock);
            P.use[index] = FREE;
            pthread_mutex_unlock(&P.lock);
            buffer = swapped ? buffer_index(egl_data) : -1;
            if (buffer < 0 || buffer >= count) {
                SAY("no buffer after the swap (%d, %d)", swapped, buffer);
                break;
            }
            if (in_use >> buffer & 1) {
                S.held++;
                if (S.told++ < 12)
                    SAY("buffer %d drawn over while the TV still had it (in use: %x)", buffer, in_use);
            }
        }

        uint32_t number, slot = 0;
        int64_t shown;
        int64_t drawn = now_ns(), planned = 0, slow_wait = 0, before_sleep = 0;
        if (due && refresh(&screen, &number, &shown)) {
            slot = place(&pace, due, P.lead, number, shown, screen.period);
            if (last_slot && (int32_t)(slot - last_slot) <= 0 && (int32_t)(slot - last_slot) > -60)
                slot = last_slot + 1;
            int32_t ahead = (int32_t)(slot - number);
            if (ahead < 0) {
                S.late++;
                slot = number;
                ahead = 0;
            }
            if (ahead < 60) {
                int64_t at = shown + (int64_t)(ahead * screen.period) + into_refresh;
                planned = at;
                int64_t from = now_ns();
                while (chip && direct && from < at - 3000000) {
                    pump(from + 3000000, 0);
                    fluxa_chip_free();
                    int64_t to = now_ns();
                    if (to - from - 3000000 > slow_wait)
                        slow_wait = to - from - 3000000;
                    from = to;
                }
                pump(at, 0);
                before_sleep = now_ns() - at;
                sleep_until(at);
            }
            if (last_slot) {
                int gap = (int)(slot - last_slot);
                S.given[gap < 0 ? 0 : gap > 5 ? 5 : gap]++;
                int three_two = fabs(pace.step - 2.5) < 0.05;
                int broken = three_two && (gap < 2 || gap > 3 || gap == last_gap);
                double moved = pace.off * screen.period / 1e6;
                if ((broken || fabs(moved) > 6) && S.told++ < 12)
                    SAY("%s: on screen %d refreshes after %d | due time %+.1f ms off the count, %.2f refreshes "
                        "after the last | drawn %.1f ms before its time | %d waiting",
                        broken ? "rhythm broken" : "due time moved", gap, last_gap, moved, pace.raw,
                        planned ? (planned - drawn) / 1e6 : -1.0, P.queued);
                last_gap = gap;
            }
            last_slot = slot;
            period_ms = screen.period / 1e6;
        }
        if (planned) {
            /* Past the end of its refresh the picture comes one refresh late. */
            int64_t over = now_ns() - planned;
            S.overslept += over > 1500000;
            if (over > S.woke)
                S.woke = over;
            if (over > 1500000 && S.told++ < 12)
                SAY("handed over %.1f ms after the planned moment | drawn %.1f ms before it | "
                    "%+.1f ms before the last sleep, a wait before took %.1f ms too long, policy %d",
                    over / 1e6, (planned - drawn) / 1e6, before_sleep / 1e6, slow_wait / 1e6,
                    sched_getscheduler(0));
        }
        void *screen_of = *(void **)(wayland + 40);
        busy(buffer) = 1;
        if (!chip || !fluxa_chip_show(buffer, screen.period)) {
            send(screen_of, 1, *(void **)(wayland + 84 + 12 * buffer), 0, 0);
            send(screen_of, 2, 0, 0, P.w, P.h);
            void *callback = make(screen_of, 3, callback_interface, 1, 0, NULL);
            int64_t *at = &given_at[number_of++ & 31];
            *at = now_ns();
            listen(callback, on_pick_up, at);
            send(screen_of, 6);
            W.flush(W.display);
        }
        if (direct) {
            /* From here on `held` says whether it is free. */
            pthread_mutex_lock(&P.lock);
            P.use[buffer] = FREE;
            pthread_mutex_unlock(&P.lock);
        }
        if (first) {
            roundtrip(W.display);
            mute(0);
            SAY("first picture shown, buffer %d, GL error %x", buffer, error());
            first = 0;
        }
        S.pictures++;
        report(pace.step);
    }
    if (screen.card >= 0)
        close(screen.card);
    int last = chip ? fluxa_chip_end() : -1;
    if (last >= 0) {
        void *screen_of = *(void **)(wayland + 40);
        send(screen_of, 1, *(void **)(wayland + 84 + 12 * last), 0, 0);
        send(screen_of, 2, 0, 0, P.w, P.h);
        send(screen_of, 6);
    }
    /* Let the last confirmations in, so none arrives for freed data. */
    if (!first)
        roundtrip(W.display);
end:
    if (direct)
        disown_buffers();
    for (int i = 0; i < IMAGES; i++)
        if (images[i])
            destroy_image(dpy, images[i]);
    GL(void, DeleteTextures, int, const unsigned *)(IMAGES, texture);
    GL(void, DeleteProgram, unsigned)(program);
}

/* Creates the surfaces mpv draws into and opens the video path below the
 * window. Whether that worked shows in fluxa_video_path_state. With `direct`
 * mpv draws into the TV's own buffers (fluxa_video_path_buffers, once open). */
int fluxa_video_path_start(void *window, int w, int h, int fps_x100, int lead_ms, int direct,
                           void **images)
{
    if (P.running)
        return 0;
    int missing = 0;
    void *wl2 = open_lib("libecore_wl2.so.1", RTLD_LOCAL);
    unsigned (*id_of)(void *) = find(wl2, "ecore_wl2_window_resource_id_get", &missing);
    P.tbm = open_lib("libtbm.so.1", RTLD_LOCAL);
    void *(*create)(int, int, uint32_t) = find(P.tbm, "tbm_surface_create", &missing);
    if (missing)
        return 0;
    P.parent = id_of(window);
    P.w = w;
    P.h = h;
    P.fps_x100 = fps_x100;
    P.lead = lead_ms * 1000000LL;
    P.stop = P.state = P.queued = 0;
    measured = 0;
    memset(P.use, 0, sizeof P.use);
    P.direct = direct;
    P.count = P.next = P.refused = 0;
    for (int i = 0; i < IMAGES && !direct; i++) {
        P.image[i] = create(w, h, FORMAT_AR24);
        images[i] = P.image[i];
        if (!P.image[i]) {
            SAY("surface %d not created", i);
            return 0;
        }
    }
    if (P.wake < 0)
        P.wake = eventfd(0, EFD_CLOEXEC | EFD_NONBLOCK);
    if (!P.parent || pthread_create(&P.thread, NULL, run, NULL)) {
        SAY("not started, window %u", P.parent);
        return 0;
    }
    P.running = 1;
    return 1;
}

int fluxa_video_path_state(void)
{
    return P.state;
}

/* The TV's own buffers for mpv to draw into; how many. EGL's test pattern is in
 * one of them. */
int fluxa_video_path_buffers(void **buffers, int *pattern)
{
    pthread_mutex_lock(&P.lock);
    int count = P.count;
    memcpy(buffers, P.buffer, count * sizeof *buffers);
    *pattern = P.pattern;
    pthread_mutex_unlock(&P.lock);
    return count;
}

/* A surface to draw the next picture into, or -1 while all are in use. */
int fluxa_video_path_take(void)
{
    int found = -1;
    pthread_mutex_lock(&P.lock);
    if (P.direct) {
        for (int i = 0; i < P.count && found < 0; i++) {
            int each = (P.next + i) % P.count;
            if (P.use[each] == FREE && !P.held[12 * each])
                found = each;
        }
        if (found >= 0)
            P.next = found + 1;
        else if (P.count)
            P.refused++;
    } else {
        for (int i = 0; i < IMAGES && found < 0 && P.queued < 3; i++)
            if (P.use[i] == FREE)
                found = i;
    }
    if (found >= 0)
        P.use[found] = DRAWING;
    pthread_mutex_unlock(&P.lock);
    return found;
}

/* The picture is drawn (or, if not, given back). `due_in` ns from now, or
 * below 0 to show it at once. */
void fluxa_video_path_give(int index, int drawn, int64_t due_in)
{
    pthread_mutex_lock(&P.lock);
    P.use[index] = drawn ? QUEUED : FREE;
    if (drawn) {
        P.due[index] = due_in < 0 ? 0 : now_ns() + due_in;
        P.queue[P.queued++] = index;
    }
    pthread_mutex_unlock(&P.lock);
    uint64_t one = 1;
    (void)!write(P.wake, &one, sizeof one);
}

void fluxa_video_path_stop(void)
{
    P.stop = 1;
    if (P.running) {
        uint64_t one = 1;
        (void)!write(P.wake, &one, sizeof one);
        pthread_join(P.thread, NULL);
        P.running = 0;
    }
    int missing = 0;
    fn_i destroy = find(P.tbm, "tbm_surface_destroy", &missing);
    for (int i = 0; i < IMAGES; i++) {
        if (P.image[i] && destroy)
            destroy(P.image[i]);
        P.image[i] = NULL;
    }
    fn_i let_go = find(P.tbm, "tbm_surface_internal_unref", &missing);
    for (int i = 0; i < BUFFERS; i++) {
        if (P.buffer[i] && let_go)
            let_go(P.buffer[i]);
        P.buffer[i] = NULL;
    }
}

/* The screen's refreshes a second, 0 until counted over three seconds. */
double fluxa_video_path_refresh(void)
{
    return measured;
}

/* Tests: hand pictures over this many microseconds into their refresh. */
void fluxa_video_path_rate(int fps_x100)
{
    if (!fps_x100 || (fps_x100 >= 2300 && fps_x100 <= 12000))
        rate_wanted = fps_x100;
}

void fluxa_video_path_handover(int us)
{
    if (us >= 0 && us <= 100000)
        into_refresh = us * 1000LL;
}
