#define _GNU_SOURCE
#include <sys/mman.h>
#include <dlfcn.h>
#include <errno.h>
#include <dirent.h>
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
static const int64_t into_refresh = 8000000;

typedef void *(*fn_p)();
typedef int (*fn_i)();
enum { FREE, DRAWING, QUEUED, READING };
enum { TWO_PASS, ONE_PASS };

enum {
    MAIN_SCALER = 7,
    MAIN_NUMBER = 0,
};

static struct {
    pthread_t thread;
    pthread_mutex_t lock;
    int running, wake, w, h, fps_x100;
    volatile int stop, state;
    unsigned parent;
    int64_t lead;
    void *image[IMAGES];
    int use[IMAGES];
    int64_t due[IMAGES];
    int queue[IMAGES], queued;
    void *tbm;
    int direct, count, next, pattern;
    void *buffer[BUFFERS];
    volatile unsigned char *held;
    _Atomic int refused;
    void *fence[IMAGES > BUFFERS ? IMAGES : BUFFERS];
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

static _Atomic double measured;

static _Atomic unsigned window_changes;

static void watch_window(int card)
{
    static uint32_t last;
    uint32_t now = fluxa_window_picture(card);
    if (now && now != last) {
        last = now;
        window_changes++;
    }
}

unsigned fluxa_video_path_window_changes(void)
{
    return window_changes;
}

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

struct pace { double at, step, bias; int64_t due; int settled, odd; uint32_t slot; int began;
              double raw, off;
              int away;
              double odd_step;
              int waited; };

static uint32_t place(struct pace *p, int64_t due, int64_t lead, uint32_t number, int64_t shown,
                      double period, double usual_step)
{
    double ideal = (double)(due - lead - shown) / period;
    double step = p->began ? (double)(due - p->due) / period : 0;
    double at = p->at - (double)number;
    if (!p->began || step < 0.3 || step > 20) {
        memset(p, 0, sizeof *p);
        at = ideal;
    } else {
        int usual = p->step && fabs(step - p->step) < 0.5;
        if (usual) {
            p->step += usual_step > 0 && fabs(p->step - usual_step) < 0.3 ? usual_step - p->step
                                                                         : (step - p->step) / 32;
            p->odd = 0;
        } else if (!p->step) {
            p->step = usual_step > 0 ? usual_step : step;
        } else {
            p->odd = p->odd && fabs(step - p->odd_step) < 0.15 ? p->odd + 1 : 1;
            p->odd_step = step;
            if (p->odd == 8) {
                p->step = step;
                p->odd = 0;
            }
        }
        double pictures = round(step / p->step);
        p->waited = pictures > 1 && fabs(step / p->step - pictures) * p->step > 0.3;
        at += p->step * (pictures < 1 ? 1 : pictures);
        p->raw = step;
        if (p->waited) {
            at = ideal;
            p->settled = 0;
        }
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

static struct {
    void *display;
    int fd;
    int (*prepare)(void *), (*read)(void *), (*pending)(void *), (*flush)(void *);
    void (*cancel)(void *);
} W;

static int64_t read_worst;

static void pump(int64_t until, int wakes)
{
    static int64_t unread;
    for (;;) {
        W.flush(W.display);
        W.pending(W.display);
        int64_t left = until - now_ns();
        int ms = left > 1500000 ? (int)((left - 500000) / 1000000) : 0;
        struct pollfd wait[2] = { { P.wake, POLLIN, 0 }, { W.fd, POLLIN, 0 } };
        if (!wakes)
            wait[0].fd = -1;
        poll(wait, unread ? 1 : 2, unread ? (ms > 1 ? 1 : ms) : ms > 2 ? 2 : ms);
        struct pollfd more = { W.fd, POLLIN, 0 };
        if (poll(&more, 1, 0) != 1 || !(more.revents & POLLIN)) {
            unread = 0;
        } else if (!unread) {
            unread = now_ns();
        } else if (now_ns() - unread > 4000000) {
            int64_t from = now_ns();
            if (!W.prepare(W.display)) {
                if (poll(&more, 1, 0) == 1 && (more.revents & POLLIN))
                    W.read(W.display);
                else
                    W.cancel(W.display);
            }
            unread = 0;
            if (now_ns() - from > read_worst)
                read_worst = now_ns() - from;
        }
        W.pending(W.display);
        if (wakes && (wait[0].revents & POLLIN)) {
            uint64_t count;
            (void)!read(P.wake, &count, sizeof count);
            return;
        }
        if (until - now_ns() <= 1500000)
            break;
    }
}

static int my_priority(void)
{
    struct sched_param p = { 0 };
    sched_getparam(0, &p);
    return p.sched_priority;
}

static int64_t waited_for_core(int file)
{
    char text[96];
    long n = file < 0 ? -1 : pread(file, text, sizeof text - 1, 0);
    if (n <= 0)
        return -1;
    text[n] = 0;
    char *second = strchr(text, 0x20);
    return second ? strtoll(second, NULL, 10) : -1;
}

static void sleep_until(int64_t at)
{
    struct timespec until = { at / 1000000000LL, at % 1000000000LL };
    clock_nanosleep(CLOCK_MONOTONIC, TIMER_ABSTIME, &until, NULL);
}

static struct {
    int pictures, late, given[6], taken[6], slow, told, told_broken;
    int64_t since, worst;
    uint32_t taken_at;
    int held, short_of;
    int overslept;
    int64_t woke;
    int64_t gpu, gpu_worst;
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
    if (read_worst > 3000000)
        SAY("reading waited up to %.1f ms for other threads", read_worst / 1e6);
    read_worst = 0;
    if (S.gpu_worst)
        SAY("the GPU was done %.1f ms after mpv on average, %.1f ms at worst",
            S.gpu / 1e6 / (S.pictures ? S.pictures : 1), S.gpu_worst / 1e6);
    int refused = atomic_exchange(&P.refused, 0);
    if (P.direct)
        SAY("one pass: mpv found no free buffer %d times (it asks again after 2 ms)", refused);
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

static void drop_buffers(void)
{
    int missing = 0;
    fn_i let_go = find(P.tbm, "tbm_surface_internal_unref", &missing);
    for (int i = 0; i < BUFFERS; i++) {
        if (P.buffer[i] && let_go)
            let_go(P.buffer[i]);
        P.buffer[i] = NULL;
    }
}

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
        int32_t about[34] = { 0 };
        about[0] = P.w;
        about[1] = P.h;
        about[3] = A.fps_x100;
        about[4] = 1;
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
    if (answered() && !pthread_tryjoin_np(A.thread, NULL)) {
        A.running = 0;
        return;
    }
    answered();
    if (!pthread_tryjoin_np(A.thread, NULL))
        A.running = 0;
}

struct threads { int pid, *tid, count; };

static void *boosting;

static const char *const FIRST[] = { "video-path", "mpv-draw", "mali-cmar", "chip" };

int fluxa_calm_the_rest(void)
{
    int back = 0;
    DIR *dir = opendir("/proc/self/task");
    for (struct dirent *d; dir && (d = readdir(dir));) {
        int tid = atoi(d->d_name);
        if (!tid)
            continue;
        int policy = sched_getscheduler(tid);
        struct sched_param p = { 0 };
        if (policy < 0 || (policy & 0xffff) != SCHED_RR || sched_getparam(tid, &p) || p.sched_priority > 5)
            continue;
        char path[64], name[32] = "";
        snprintf(path, sizeof path, "/proc/self/task/%d/comm", tid);
        int file = open(path, O_RDONLY | O_CLOEXEC);
        if (file >= 0) {
            (void)!read(file, name, sizeof name - 1);
            close(file);
        }
        int first = 0;
        for (unsigned i = 0; i < sizeof FIRST / sizeof *FIRST; i++)
            first |= !strncmp(name, FIRST[i], strlen(FIRST[i]));
        if (first) {
            if (!(policy & 0x40000000))
                sched_setscheduler(tid, SCHED_RR | 0x40000000, &p);
            continue;
        }
        p.sched_priority = 0;
        back += !sched_setscheduler(tid, SCHED_OTHER, &p);
    }
    if (dir)
        closedir(dir);
    return back;
}

static void *calm_soon(void *arg)
{
    (void)arg;
    int back = 0;
    struct sched_param plain = { 0 };
    sched_setscheduler(0, SCHED_OTHER, &plain);
    for (int i = 0; i < 40; i++) {
        back += fluxa_calm_the_rest();
        struct timespec wait = { 0, 50000000 };
        nanosleep(&wait, NULL);
    }
    SAY("real-time priority: taken back from %d other threads", back);
    return NULL;
}

void fluxa_precise(int on)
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
    SAY("real-time priority -> %d", result);
    pthread_t soon;
    if (!pthread_create(&soon, NULL, calm_soon, NULL))
        pthread_detach(soon);
}

static void *run(void *unused)
{
    pthread_setname_np(pthread_self(), "video-path");
    fluxa_precise(1);
    int64_t begun = now_ns(), loaded, granted;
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
    loaded = now_ns();
    if (!missing) {
        registered = sign_up(conflict, NULL, &handle, NULL);
        request[0] = 1;
        request[1] = MAIN_SCALER;
        request[21] = 2;
        if (!registered)
            allocated = take(handle, request, given);
    }
    granted = now_ns();
    int opened = -1;
    if (!allocated) {
        const char *platform = getenv("EGL_PLATFORM");
        char *before = platform ? strdup(platform) : NULL;
        opened = init(P.parent, MAIN_NUMBER, P.w, P.h);
        if (before)
            setenv("EGL_PLATFORM", before, 1);
        else
            unsetenv("EGL_PLATFORM");
        free(before);
    }
    if (now_ns() - begun > 300000000)
        SAY("slow to open: libraries %lld ms, the TV's scaler %lld, its window %lld",
            (long long)(loaded - begun) / 1000000, (long long)(granted - loaded) / 1000000,
            (long long)(now_ns() - granted) / 1000000);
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
    fluxa_precise(0);
    SAY("closed");
    return NULL;
}

static void tell_buffers(char *wayland, int count, int fps_x100)
{
    enum { WORDS = 150, KIND = 0, RATE = 7, BUFFER = 12, MAGIC = 149 };
    if (fps_x100 < 2300 || fps_x100 > 3000)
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
    size_t size = 8 << 20;
    char *fill = malloc(size);
    if (fill) {
        memset(fill, 1, size);
        __asm__ volatile("" : : "r"(fill) : "memory");
        free(fill);
    }
    SAY("%d buffers now say %.2f fps, said %.2f", told, fps_x100 / 100.0, was / 100.0);
}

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
    (void)buffer;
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
        ref(made[i]);
        P.buffer[i] = made[i];
    }
    P.held = (volatile unsigned char *)wayland + 88;
    P.count = count;
    pthread_mutex_unlock(&P.lock);
    SAY("one pass: mpv draws into the TV's %d buffers, %dx%d", count, width(made[0]), height(made[0]));
    return 1;
}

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

static struct {
    void *display;
    void *(*create)(void *, unsigned, const int *);
    unsigned (*drop)(void *, void *);
    int (*wait)(void *, void *, int, uint64_t);
    void (*flush)(void), (*finish)(void);
} F;

static void *drawn_fence(void)
{
    if (!F.create) {
        void *(*display)(void) = (void *(*)(void))proc("eglGetCurrentDisplay");
        F.display = display ? display() : NULL;
        F.drop = (unsigned (*)(void *, void *))proc("eglDestroySyncKHR");
        F.wait = (int (*)(void *, void *, int, uint64_t))proc("eglClientWaitSyncKHR");
        F.flush = (void (*)(void))proc("glFlush");
        F.finish = (void (*)(void))proc("glFinish");
        F.create = (void *(*)(void *, unsigned, const int *))proc("eglCreateSyncKHR");
    }
    void *fence = F.display && F.create && F.drop && F.wait && F.flush && F.finish ? F.create(F.display, 0x30F9, NULL) : NULL;
    if (fence) {
        F.flush();
    } else if (F.finish)
        F.finish();
    return fence;
}


static int wait_for_gpu(void *fence, int chip)
{
    int64_t from = now_ns();
    int state;
    while ((state = F.wait(F.display, fence, 0, 2000000)) == 0x30F5 && now_ns() - from < 1000000000 && !P.stop) {
        pump(now_ns(), 0);
        if (chip)
            fluxa_chip_free();
    }
    F.drop(F.display, fence);
    int64_t took = now_ns() - from;
    if (took > 15000000)
        SAY("the GPU took %.0f ms longer than mpv for a picture", took / 1e6);
    S.gpu += took;
    if (took > S.gpu_worst)
        S.gpu_worst = took;
    return state != 0x30F5;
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
    crop(0, 0, P.w, P.h / 2);
    geometry(0, 0, P.w, P.h);
#define busy(i) (*(volatile unsigned char *)(wayland + 88 + 12 * (i)))
    int chip = fluxa_chip_open(wayland, count, P.fps_x100, P.direct ? keep_buffer : (void (*)(int))release);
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
    int sched_file = open("/proc/thread-self/schedstat", O_RDONLY | O_CLOEXEC);
    struct pace pace = { 0 };
    memset(&S, 0, sizeof S);
    int first = 1, number_of = 0;
    uint32_t last_slot = 0;
    int last_gap = 0;
    P.state = 1;
    while (!P.stop) {
        pthread_mutex_lock(&P.lock);
        int index = -1;
        void *finished = NULL;
        int64_t due = 0;
        if (P.queued) {
            index = P.queue[0];
            finished = P.fence[index];
            P.fence[index] = NULL;
            due = P.due[index];
            memmove(P.queue, P.queue + 1, --P.queued * sizeof P.queue[0]);
            P.use[index] = READING;
        }
        pthread_mutex_unlock(&P.lock);
        if (index < 0) {
            int64_t until = now_ns() + (chip && direct ? 3000000 : 100000000);
            pump(until, 1);
            if (chip)
                fluxa_chip_free();
            continue;
        }
        if (finished && !wait_for_gpu(finished, chip)) {
            if (!P.stop)
                SAY("a picture was not done after 1 s, not shown");
            pthread_mutex_lock(&P.lock);
            P.use[index] = FREE;
            pthread_mutex_unlock(&P.lock);
            continue;
        }
        int buffer = index;
        if (!direct) {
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
            bind(0x0DE1, texture[index]);
            draw(4, 0, 3);
            void *done = fence(0x9117, 0);
            unsigned in_use = 0;
            for (int i = 0; i < count; i++)
                in_use |= (unsigned)(busy(i) != 0) << i;
            int swapped = swap(dpy, surface);
            if (done) {
                int64_t from = now_ns();
                while (wait_fence(done, 1, 100000000) == 0x911B && now_ns() - from < 1000000000 && !P.stop) {}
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
        int64_t drawn = now_ns(), planned = 0, slow_wait = 0, before_sleep = 0, core_wait = -1;
        if (due && refresh(&screen, &number, &shown)) {
            double usual_step = P.fps_x100 >= 1000 ? 1e11 / P.fps_x100 / screen.period : 0;
            slot = place(&pace, due, P.lead, number, shown, screen.period, usual_step);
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
                if (chip)
                    fluxa_chip_arm(buffer, at, shown + (int64_t)((ahead + 1) * screen.period));
                int64_t from = now_ns();
                int64_t until = chip ? at - 7000000 : at;
                while (chip && direct && from < until - 3000000) {
                    pump(from + 3000000, 0);
                    fluxa_chip_free();
                    int64_t to = now_ns();
                    if (to - from - 3000000 > slow_wait)
                        slow_wait = to - from - 3000000;
                    from = to;
                }
                if (!chip)
                    pump(at, 0);
                else if (now_ns() < until)
                    pump(until, 0);
                for (int64_t now = now_ns(); chip && now < at - 3000000; now = now_ns()) {
                    fluxa_chip_free();
                    sleep_until(now + 2000000);
                }
                before_sleep = now_ns() - at;
                core_wait = waited_for_core(sched_file);
                sleep_until(at);
            }
            if (last_slot) {
                int gap = (int)(slot - last_slot);
                S.given[gap < 0 ? 0 : gap > 5 ? 5 : gap]++;
                int three_two = fabs(pace.step - 2.5) < 0.05;
                int broken = three_two && (gap < 2 || gap > 3 || gap == last_gap);
                double moved = pace.off * screen.period / 1e6;
                if (broken && pace.raw > 5.5) {
                    SAY("a picture stayed for %d refreshes, %.2f were asked for", gap, pace.raw);
                    broken = 0;
                }
                if (broken ? S.told_broken++ < 12 : fabs(moved) > 6 && S.told++ < 3)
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
            int64_t over = now_ns() - planned;
            S.overslept += over > 1500000;
            if (over > S.woke)
                S.woke = over;
            if (over > 1500000 && S.told++ < 12)
                SAY("handed over %.1f ms after the planned moment | drawn %.1f ms before it | "
                    "%+.1f ms before the last sleep, a wait before took %.1f ms too long, policy %d priority %d, "
                    "core %d, %.1f ms of the last sleep spent waiting for a core",
                    over / 1e6, (planned - drawn) / 1e6, before_sleep / 1e6, slow_wait / 1e6,
                    sched_getscheduler(0), my_priority(), sched_getcpu(),
                    core_wait < 0 ? -1.0 : (waited_for_core(sched_file) - core_wait) / 1e6);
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
        watch_window(screen.card);
        S.pictures++;
        report(pace.step);
    }
    if (sched_file >= 0)
        close(sched_file);
    if (screen.card >= 0)
        close(screen.card);
    int last = chip ? fluxa_chip_end() : -1;
    if (last >= 0) {
        void *screen_of = *(void **)(wayland + 40);
        send(screen_of, 1, *(void **)(wayland + 84 + 12 * last), 0, 0);
        send(screen_of, 2, 0, 0, P.w, P.h);
        send(screen_of, 6);
    }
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

int fluxa_video_path_start(void *window, int w, int h, int fps_x100, int lead_ms, int route,
                           void **images)
{
    if (P.running)
        return 0;
    int direct = route != TWO_PASS;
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

int fluxa_video_path_buffers(void **buffers, int *pattern)
{
    pthread_mutex_lock(&P.lock);
    int count = P.count;
    memcpy(buffers, P.buffer, count * sizeof *buffers);
    *pattern = P.pattern;
    pthread_mutex_unlock(&P.lock);
    return count;
}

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

int64_t fluxa_video_path_now(void)
{
    return now_ns();
}

void fluxa_video_path_give(int index, int drawn, int64_t due)
{
    void *fence = drawn ? drawn_fence() : NULL;
    pthread_mutex_lock(&P.lock);
    P.use[index] = drawn ? QUEUED : FREE;
    if (drawn) {
        P.due[index] = due;
        void *old = P.fence[index];
        P.fence[index] = fence;
        fence = old;
        P.queue[P.queued++] = index;
    }
    pthread_mutex_unlock(&P.lock);
    if (fence)
        F.drop(F.display, fence);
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
    for (unsigned i = 0; i < sizeof P.fence / sizeof *P.fence; i++) {
        if (P.fence[i])
            F.drop(F.display, P.fence[i]);
        P.fence[i] = NULL;
    }
    int missing = 0;
    fn_i destroy = find(P.tbm, "tbm_surface_destroy", &missing);
    for (int i = 0; i < IMAGES; i++) {
        if (P.image[i] && destroy)
            destroy(P.image[i]);
        P.image[i] = NULL;
    }
    drop_buffers();
}

double fluxa_video_path_refresh(void)
{
    return measured;
}
