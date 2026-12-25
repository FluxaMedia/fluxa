/* The "chip" picture path: hands each picture straight to one of the TV's video
 * planes, as the TV's own player does, instead of through its window system.
 *
 * video_path.c still opens Samsung's video output and draws into its buffers.
 * Those are the display driver's own (four of them); what a commit carries is
 * only a 4 KB block that says "show number n". Here each such block gets a
 * framebuffer of ours, and one drmModeSetPlane per picture shows it. The window
 * system places the plane with the first pictures and gets it back at the end.
 * Whatever fails here, the window system goes on showing the pictures. */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <sched.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <time.h>
#include <unistd.h>

#include "chip.h"

#define SAY(...) (fprintf(stderr, "chip: " __VA_ARGS__), fputc('\n', stderr))
#define BUFFERS 4
#define BLOCK 4096
/* The block's 32-bit fields. */
enum { KIND = 0, RATE = 7, NUMBER = 12, MAGIC = 149, FROM_MEMORY = 9 };
/* The video planes' values of the driver's property plane_type. */
#define MAIN_VIDEO 5
#define SECOND_VIDEO 6
/* SetPlane flags of the TV's player, with all sizes 0: only the picture. */
#define KEEP_PLACE 6
/* AddFB2 flag: this framebuffer is a block, not pixels. */
#define IS_BLOCK 1
/* Pictures the window system must have shown first. */
#define SETTLED 12

/* From libdrm's xf86drmMode.h. */
struct plane_list { uint32_t count, *ids; };
struct plane { uint32_t formats, *format, id, crtc, fb, crtc_x, crtc_y, x, y, possible, gamma; };
struct props { uint32_t count, *ids; uint64_t *values; };
struct prop { uint32_t id, flags; char name[32]; };

static struct {
    struct plane_list *(*list)(int);
    void (*free_list)(struct plane_list *);
    struct plane *(*plane)(int, uint32_t);
    void (*free_plane)(struct plane *);
    struct props *(*props)(int, uint32_t, uint32_t);
    void (*free_props)(struct props *);
    struct prop *(*prop)(int, uint32_t);
    void (*free_prop)(struct prop *);
    int (*cap)(int, uint64_t, uint64_t);
    int (*add)(int, uint32_t, uint32_t, uint32_t, const uint32_t *, const uint32_t *, const uint32_t *,
               uint32_t *, uint32_t);
    int (*drop)(int, uint32_t);
    int (*set)(int, uint32_t, uint32_t, uint32_t, uint32_t, int32_t, int32_t, uint32_t, uint32_t, uint32_t,
               uint32_t, uint32_t, uint32_t);
} D;

static struct {
    int card, count, usable, on, last;
    uint32_t plane, handle[BUFFERS], fb[BUFFERS], seen;
    void *block[BUFFERS];
    char *output; /* the library's data about its window */
    void (*give_back)(int);
    unsigned char theirs[BUFFERS]; /* the window system has it and will release it */
    int64_t free_at[BUFFERS];      /* off the screen by then; 0: not waiting for that */
    int settled, waited;
    int shown, slow, taken_back, told; /* the first three since the last report */
    int64_t worst, since;
} C = { .card = -1 };

#define busy(i) (*(volatile unsigned char *)(C.output + 88 + 12 * (i)))

/* The second thread. Alone, the video path's thread woke 3 to 7 ms late about
 * once in 20 s, and the picture came one refresh late. This one waits for the
 * same moment on another core and makes only the call itself. */
/* Kept with the number of the turn (turn * 4 + state): waking very late, it must
 * not show the next picture early. */
enum { IDLE, ARMED, TAKEN, DONE };
static struct {
    pthread_t thread;
    pthread_mutex_t lock;
    pthread_cond_t wake;
    int running, stop, core;
    unsigned turn;
    atomic_uint state;
    uint32_t crtc, fb;
    int64_t at, end, done;
    int result, why;
    int saved, late; /* since the last report */
    int64_t latest;
} B = { .lock = PTHREAD_MUTEX_INITIALIZER, .wake = PTHREAD_COND_INITIALIZER };
static void *backup(void *unused);

static int64_t now_ns(void)
{
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return t.tv_sec * 1000000000LL + t.tv_nsec;
}

static int find_calls(void)
{
    static const char *const names[] = {
        "drmModeGetPlaneResources", "drmModeFreePlaneResources", "drmModeGetPlane", "drmModeFreePlane",
        "drmModeObjectGetProperties", "drmModeFreeObjectProperties", "drmModeGetProperty",
        "drmModeFreeProperty", "drmSetClientCap", "drmModeAddFB2", "drmModeRmFB", "drmModeSetPlane",
    };
    void *lib = dlopen("libdrm.so.2", RTLD_NOW);
    for (unsigned i = 0; i < sizeof names / sizeof *names; i++) {
        void *f = lib ? dlsym(lib, names[i]) : NULL;
        if (!f) {
            SAY("%s is missing", lib ? names[i] : "libdrm");
            return 0;
        }
        memcpy((char *)&D + i * sizeof f, &f, sizeof f);
    }
    return 1;
}

/* The picture on our video plane; its display controller in `crtc`. */
static uint32_t on_plane(uint32_t *crtc)
{
    struct plane *p = D.plane(C.card, C.plane);
    if (!p)
        return 0;
    uint32_t fb = p->fb;
    if (crtc)
        *crtc = p->crtc;
    D.free_plane(p);
    return fb;
}

static int ours(uint32_t fb)
{
    for (int i = 0; fb && i < BUFFERS; i++)
        if (C.fb[i] == fb)
            return 1;
    return 0;
}

static uint32_t video_plane(uint64_t type)
{
    uint32_t found = 0;
    struct plane_list *list = D.list(C.card);
    for (uint32_t i = 0; list && i < list->count && !found; i++) {
        struct props *all = D.props(C.card, list->ids[i], 0xeeeeeeee);
        for (uint32_t k = 0; all && k < all->count; k++) {
            struct prop *p = D.prop(C.card, all->ids[k]);
            if (p && !strcmp(p->name, "plane_type") && all->values[k] == type)
                found = list->ids[i];
            if (p)
                D.free_prop(p);
        }
        if (all)
            D.free_props(all);
    }
    if (list)
        D.free_list(list);
    return found;
}

static uint64_t value(int card, uint32_t id, const char *name)
{
    uint64_t found = ~0ull;
    struct props *all = D.props(card, id, 0xeeeeeeee);
    for (uint32_t k = 0; all && k < all->count; k++) {
        struct prop *p = D.prop(card, all->ids[k]);
        if (p && !strcmp(p->name, name))
            found = all->values[k];
        if (p)
            D.free_prop(p);
    }
    if (all)
        D.free_props(all);
    return found;
}

/* The picture on the plane of the windows, 0 while one of the TV's own menus is
 * shown over them (they have a plane of their own). Only looks. */
uint32_t fluxa_window_picture(int card)
{
    static int looked;
    static uint32_t windows, menus[4];
    if (card < 0 || looked < 0)
        return 0;
    if (!looked) {
        looked = -1;
        if (!find_calls())
            return 0;
        D.cap(card, 2, 1);
        int count = 0;
        struct plane_list *list = D.list(card);
        for (uint32_t i = 0; list && i < list->count; i++) {
            if (!windows && value(card, list->ids[i], "type") == 1)
                windows = list->ids[i];
            else if (count < 4 && value(card, list->ids[i], "plane_type") == 1)
                menus[count++] = list->ids[i];
        }
        if (list)
            D.free_list(list);
        SAY("windows on plane %u, the TV's menus on %u %u %u %u", windows, menus[0], menus[1], menus[2], menus[3]);
        if (!windows)
            return 0;
        looked = 1;
    }
    for (int i = 0; i < 4 && menus[i]; i++) {
        struct plane *p = D.plane(card, menus[i]);
        uint32_t fb = p ? p->fb : 0;
        if (p)
            D.free_plane(p);
        if (fb)
            return 0;
    }
    struct plane *p = D.plane(card, windows);
    uint32_t fb = p ? p->fb : 0;
    if (p)
        D.free_plane(p);
    return fb;
}

/* A framebuffer with a copy of the library's block for its buffer `i`, made
 * the way the TV's player makes its own. */
static int make_block(int i, int fps_x100)
{
    const int32_t *about = *(const int32_t **)(C.output + 160 + 24 * i);
    if (!about || about[KIND] != FROM_MEMORY || about[MAGIC] != 0x1234abcd || about[NUMBER] != i) {
        SAY("the block of buffer %d is not as expected", i);
        return 0;
    }
    struct { uint64_t size; uint32_t flags, handle; } memory = { BLOCK, 4, 0 };
    if (ioctl(C.card, 0xC0106440u, &memory)) {
        SAY("no memory for a block: %s", strerror(errno));
        return 0;
    }
    C.handle[i] = memory.handle;
    struct { uint32_t handle, pad; uint64_t offset; } map = { memory.handle, 0, 0 };
    void *at = MAP_FAILED;
    if (!ioctl(C.card, 0xC01064B3u, &map))
        at = mmap64(NULL, BLOCK, PROT_READ | PROT_WRITE, MAP_SHARED, C.card, (off64_t)map.offset);
    if (at == MAP_FAILED) {
        SAY("a block cannot be written: %s", strerror(errno));
        return 0;
    }
    C.block[i] = at;
    int32_t copy[BLOCK / 4] = { 0 };
    memcpy(copy, about, 600);
    if (fps_x100 >= 1000 && fps_x100 <= 6000)
        copy[RATE] = fps_x100;
    memcpy(at, copy, BLOCK);
    uint32_t handles[4] = { memory.handle }, pitches[4] = { 16384 }, offsets[4] = { 0 };
    if (D.add(C.card, 4096, 4096, 0x34325258, handles, pitches, offsets, &C.fb[i], IS_BLOCK)) {
        SAY("no framebuffer for a block: %s", strerror(errno));
        C.fb[i] = 0;
        return 0;
    }
    if (!i)
        SAY("blocks say %dx%d at %.2f fps", (int)copy[3], (int)copy[4], copy[RATE] / 100.0);
    return 1;
}

int fluxa_chip_open(char *output, int count, int second, int fps_x100, void (*give_back)(int))
{
    fluxa_chip_close();
    memset(&C, 0, sizeof C);
    C.card = C.last = -1;
    C.output = output;
    C.count = count;
    C.give_back = give_back;
    if (count < 3 || count > BUFFERS) {
        SAY("%d buffers, not used", count);
        return 0;
    }
    C.card = open("/dev/dri/card0", O_RDWR | O_CLOEXEC);
    if (C.card < 0 || !find_calls()) {
        SAY("not used, card %d", C.card);
        fluxa_chip_close();
        return 0;
    }
    D.cap(C.card, 2, 1); /* list all planes */
    uint32_t plane = video_plane(second ? SECOND_VIDEO : MAIN_VIDEO);
    int ready = plane != 0;
    if (!ready)
        SAY("the %s video plane was not found", second ? "second" : "main");
    C.plane = plane;
    for (int i = 0; ready && i < count; i++)
        ready = make_block(i, fps_x100);
    if (!ready) {
        fluxa_chip_close();
        return 0;
    }
    C.usable = 1;
    if (!pthread_create(&B.thread, NULL, backup, NULL))
        B.running = 1;
    else
        SAY("no second thread");
    SAY("ready: plane %u, pictures %u %u %u %u", C.plane, C.fb[0], C.fb[1], C.fb[2], C.fb[3]);
    return 1;
}

/* The library tells that the window system released a buffer. */
void fluxa_chip_released(int i)
{
    if (i < 0 || i >= C.count)
        return;
    if (C.theirs[i]) {
        C.theirs[i] = 0;
        C.give_back(i);
    } else if ((C.on && C.last == i) || C.free_at[i]) {
        /* It let go of a picture we took over since: still in use. */
        busy(i) = 1;
    }
}

/* Frees the buffers that have left the screen since. */
void fluxa_chip_free(void)
{
    int64_t now = now_ns();
    for (int i = 0; i < C.count; i++) {
        if (!C.free_at[i] || now < C.free_at[i])
            continue;
        C.free_at[i] = 0;
        busy(i) = 0;
        C.give_back(i);
    }
}

static void report(void)
{
    int64_t now = now_ns();
    if (now - C.since < 10000000000LL)
        return;
    SAY("10s: %d pictures handed over, worst %.1f ms, %d over 4 ms | %d times the plane had another picture | "
        "%d by the second thread | up to %.1f ms after the planned moment, %d missed their refresh",
        C.shown, C.worst / 1e6, C.slow, C.taken_back, B.saved, B.latest / 1e6, B.late);
    B.saved = B.late = 0;
    B.latest = 0;
    C.shown = C.slow = C.taken_back = 0;
    C.worst = 0;
    C.since = now;
}

static void *backup(void *unused)
{
    pthread_setname_np(pthread_self(), "video-path-2");
    fluxa_precise(1);
    unsigned seen = 0;
    int away_from = -1;
    for (;;) {
        pthread_mutex_lock(&B.lock);
        while (!B.stop && B.turn == seen)
            pthread_cond_wait(&B.wake, &B.lock);
        seen = B.turn;
        int stop = B.stop, core = B.core;
        int64_t at = B.at + 200000;
        pthread_mutex_unlock(&B.lock);
        if (stop)
            break;
        if (core >= 0 && core != away_from) {
            cpu_set_t set;
            CPU_ZERO(&set);
            for (int i = 0; i < 4; i++)
                if (i != core)
                    CPU_SET(i, &set);
            sched_setaffinity(0, sizeof set, &set);
            away_from = core;
        }
        struct timespec until = { at / 1000000000LL, at % 1000000000LL };
        clock_nanosleep(CLOCK_MONOTONIC, TIMER_ABSTIME, &until, NULL);
        unsigned armed = seen * 4 + ARMED;
        if (!atomic_compare_exchange_strong(&B.state, &armed, seen * 4 + TAKEN))
            continue;
        errno = 0;
        B.result = D.set(C.card, C.plane, B.crtc, B.fb, KEEP_PLACE, 0, 0, 0, 0, 0, 0, 0, 0);
        B.why = errno ? errno : -B.result;
        B.done = now_ns();
        atomic_store(&B.state, seen * 4 + DONE);
    }
    fluxa_precise(0);
    return unused;
}

/* `end`: when that refresh ends. Later the picture comes a refresh late. */
void fluxa_chip_arm(int i, int64_t at, int64_t end)
{
    if (!C.on || !C.usable || !B.running || !B.crtc || i < 0 || i >= C.count)
        return;
    pthread_mutex_lock(&B.lock);
    B.fb = C.fb[i];
    B.at = at;
    B.end = end;
    B.core = sched_getcpu();
    B.turn = (B.turn + 1) & 0xffffff;
    atomic_store(&B.state, B.turn * 4 + ARMED);
    pthread_cond_signal(&B.wake);
    pthread_mutex_unlock(&B.lock);
}

/* Hands over a drawn buffer; 0 if the window system has to. */
int fluxa_chip_show(int i, double period)
{
    if (i < 0 || i >= C.count)
        return 0;
    if (!C.usable) {
        C.theirs[i] = 1;
        return 0;
    }
    /* The second thread may have shown it already. */
    unsigned armed = B.turn * 4 + ARMED;
    int was_armed = 1, done = 0;
    if (!atomic_compare_exchange_strong(&B.state, &armed, IDLE)) {
        was_armed = done = armed % 4 != IDLE;
        while (done && atomic_load(&B.state) % 4 != DONE)
            usleep(100);
        atomic_store(&B.state, IDLE);
    }
    uint32_t crtc = 0, fb = on_plane(&crtc);
    if (!C.on) {
        /* Its last picture must be up, or it would come over ours. That the
         * plane changes with our pictures also shows it is the right one. */
        int up = fb && crtc && fb != C.seen;
        C.seen = fb;
        C.settled += up;
        C.waited++;
        if (!up || C.settled < SETTLED) {
            if (C.waited == 240) {
                SAY("the plane does not follow our pictures (%d of %d, picture %u, controller %u), not used",
                    C.settled, C.waited, fb, crtc);
                C.usable = 0;
            }
            C.theirs[i] = 1;
            return 0;
        }
    } else if (!done && fb != C.fb[C.last]) {
        C.taken_back++;
        if (C.told++ < 8)
            SAY("the plane had picture %u instead of ours, %u", fb, C.fb[C.last]);
    }
    int64_t from = now_ns();
    errno = 0;
    int result = done ? B.result : crtc ? D.set(C.card, C.plane, crtc, C.fb[i], KEEP_PLACE, 0, 0, 0, 0, 0, 0, 0, 0) : -ENODEV;
    int why = done ? B.why : errno ? errno : -result;
    int64_t now = now_ns();
    B.crtc = crtc;
    if (was_armed) {
        int64_t late = (done ? B.done : now) - B.at;
        B.saved += done;
        B.late += B.at + late > B.end;
        if (late > B.latest)
            B.latest = late;
    }
    if (result) {
        SAY("the driver refused a picture (%s), the window system shows them", strerror(why));
        if (C.on && C.last != i)
            C.free_at[C.last] = now + (int64_t)(4 * period);
        C.usable = C.on = 0;
        C.free_at[i] = 0;
        C.theirs[i] = 1;
        return 0;
    }
    /* The picture before goes at the next refresh, 3 ms from now; one more to be safe.
     * The second plane has only three buffers: this decides how early mpv can start.
     * With four there is no hurry. */
    int64_t gone = now + (int64_t)((C.count < 4 ? 1.2 : 1.8) * period);
    if (!C.on) {
        /* From here on buffers come back by the clock. */
        for (int k = 0; k < C.count; k++) {
            if (k != i && busy(k))
                C.free_at[k] = gone;
            C.theirs[k] = 0;
        }
        C.since = now;
        SAY("pictures now go straight to the plane (controller %u), first in %.1f ms", crtc, (now - from) / 1e6);
    } else if (C.last != i) {
        C.free_at[C.last] = gone;
    }
    C.on = 1;
    C.last = i;
    C.free_at[i] = 0;
    busy(i) = 1;
    C.shown++;
    C.slow += now - from > 4000000;
    if (now - from > C.worst)
        C.worst = now - from;
    report();
    return 1;
}

/* Playback ends: the buffer the window system has to show once more, to get
 * the plane back, or -1 if it has it. */
int fluxa_chip_end(void)
{
    if (!C.on)
        return -1;
    C.on = C.usable = 0;
    C.theirs[C.last] = 1;
    return C.last;
}

/* Waits a moment until none of our pictures is on the plane. */
static int left_plane(void)
{
    for (int tries = 0; tries < 15; tries++) {
        if (!ours(on_plane(NULL)))
            return 1;
        usleep(10000);
    }
    return 0;
}

void fluxa_chip_close(void)
{
    if (B.running) {
        pthread_mutex_lock(&B.lock);
        B.stop = 1;
        pthread_cond_signal(&B.wake);
        pthread_mutex_unlock(&B.lock);
        pthread_join(B.thread, NULL);
        B.running = B.stop = 0;
        B.crtc = 0;
        atomic_store(&B.state, IDLE);
    }
    if (C.card < 0)
        return;
    /* The driver blanks a plane whose picture is removed. */
    if (C.plane && !left_plane())
        SAY("our picture is still up, the plane goes blank");
    for (int i = 0; i < BUFFERS; i++) {
        if (C.fb[i])
            D.drop(C.card, C.fb[i]);
        if (C.block[i])
            munmap(C.block[i], BLOCK);
        if (C.handle[i]) {
            uint32_t handle[2] = { C.handle[i], 0 };
            ioctl(C.card, 0x40086409u, handle);
        }
        C.fb[i] = C.handle[i] = 0;
        C.block[i] = NULL;
    }
    close(C.card);
    C.card = -1;
    C.usable = C.on = 0;
    SAY("closed");
}
