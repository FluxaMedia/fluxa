/* A probe, off unless the setting hi10pScreen is "plane2": can an app show its
 * own pictures on the TV's second video plane while the TV's decoder works for
 * it on the main one? The way of Samsung's own 360 degree player: the second
 * scaler from the TV's resource manager, memory of the second plane, and a
 * surface below the window. mpv's pictures are drawn, but not shown.
 *
 * Steps, each one in the log as "plane 2: ...": 5 s nothing of ours (is the
 * decoder's own picture to be seen?), 8 s a still test picture, then a white
 * box that moves one step (1/24 of the width) per picture at 23.976 fps, until
 * the video closes. Whatever fails, everything is given back.
 *
 * The window system knows the planes by number: 0 main, 1 second. Anything it
 * does not know, such as the resource manager's id, lands on the main plane.
 * So the probe looks at the display itself, and ends when its picture is not
 * on the second plane.
 *
 * It sends no picture settings, and only shows its own buffers. */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <fcntl.h>
#include <math.h>
#include <poll.h>
#include <pthread.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <time.h>
#include <unistd.h>

#define SAY(...) (fprintf(stderr, "plane 2: " __VA_ARGS__), fputc('\n', stderr))
#define BUFFERS 3 /* the second plane has no more */
#define STRIDE 3840
#define LINES 2160
#define NV12 0x3231564E
#define EXTERNAL 0x8D65
#define SECOND_SCALER 16 /* category Video_Scaler_Sub */
#define SECOND_PLANE 18  /* the device behind it; 11 would be the main one */
#define SECOND_NUMBER 1   /* and the window system's number for it */
/* The display driver's property plane_type. */
#define MAIN_VIDEO 5
#define SECOND_VIDEO 6
#define INTO_REFRESH 8000000

typedef void *(*fn_p)();
typedef int (*fn_i)();
union address { void *at; uint64_t whole; };
/* tbm_surface_info_s */
struct layout {
    uint32_t w, h, format, bpp, size, planes;
    struct { void *at; uint32_t size, offset, stride; void *more[3]; } plane[4];
    void *more[4];
};

static struct {
    pthread_t thread;
    int running, w, h;
    unsigned parent;
    volatile int stop, state; /* 1 working, -1 over */
} P;

/* Library functions, found once. */
static struct {
    fn_i sign_up, leave, take, give, device;
    void *(*bufmgr)(int);
    void (*end_bufmgr)(void *);
    void *(*allocate)(void *, int, int);
    void (*unref)(void *);
    union address (*map)(void *, int, int);
    int (*unmap)(void *), (*size)(void *);
    void *(*wrap)(struct layout *, void **, int);
    void (*unwrap)(void *);
    int (*init)(unsigned, int, unsigned, unsigned);
    fn_i finish, egl_data, crop, geometry, mute, on_release;
    fn_p global, proc;
    fn_i fd, roundtrip, listen, prepare, read, pending, flush;
    void (*cancel)(void *), (*destroy)(void *), (*send)(void *, unsigned, ...);
    void *(*make)(void *, unsigned, const void *, unsigned, unsigned, ...);
    const void *callback;
} L;

static struct { void *y, *c, *surface, *image; unsigned texture, frame; } B[BUFFERS];
static char *wayland; /* the library's data: +40 surface, +84 buffers, +88 in use */
#define BUFFER(i) (*(void **)(wayland + 84 + 12 * (i)))
#define BUSY(i) (*(volatile unsigned char *)(wayland + 88 + 12 * (i)))
#define GL(result, name, ...) ((result (*)(__VA_ARGS__))L.proc("gl" #name))

void fluxa_plane_watch(void);

static int64_t now_ns(void)
{
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return t.tv_sec * 1000000000LL + t.tv_nsec;
}

static int load(void)
{
    /* libgfx-video-output uses this one without naming it. */
    dlopen("libxdg-shell-unstable-v6-client.so.0", RTLD_NOW | RTLD_GLOBAL);
    static const struct { const char *lib, *name; void *to; } wanted[] = {
        { "libtv-resource-manager.so.1", "rm_register", &L.sign_up },
        { "libtv-resource-manager.so.1", "rm_unregister", &L.leave },
        { "libtv-resource-manager.so.1", "rm_allocate_resources", &L.take },
        { "libtv-resource-manager.so.1", "rm_deallocate_resources", &L.give },
        { "libtv-resource-manager.so.1", "rm_find_device_id", &L.device },
        { "libtbm.so.1", "tbm_bufmgr_init", &L.bufmgr },
        { "libtbm.so.1", "tbm_bufmgr_deinit", &L.end_bufmgr },
        { "libtbm.so.1", "tbm_bo_alloc", &L.allocate },
        { "libtbm.so.1", "tbm_bo_unref", &L.unref },
        { "libtbm.so.1", "tbm_bo_map", &L.map },
        { "libtbm.so.1", "tbm_bo_unmap", &L.unmap },
        { "libtbm.so.1", "tbm_bo_size", &L.size },
        { "libtbm.so.1", "tbm_surface_internal_create_with_bos", &L.wrap },
        { "libtbm.so.1", "tbm_surface_destroy", &L.unwrap },
        { "libgfx-video-output.so.0", "Gfx_Videooutput_Initialize", &L.init },
        { "libgfx-video-output.so.0", "Gfx_Videooutput_Finalize", &L.finish },
        { "libgfx-video-output.so.0", "Gfx_Videooutput_Get_EGLData", &L.egl_data },
        { "libgfx-video-output.so.0", "Gfx_Videooutput_Set_Crop_Size", &L.crop },
        { "libgfx-video-output.so.0", "Gfx_Videooutput_Set_Geometry", &L.geometry },
        { "libgfx-video-output.so.0", "Gfx_Videooutput_Set_Mute", &L.mute },
        { "libgfx-video-output.so.0", "Gfx_Videooutput_Wayland_Register_Release_Cb", &L.on_release },
        { "libgfx-video-output.so.0", "get_videooutput_global_data", &L.global },
        { "libEGL.so.1", "eglGetProcAddress", &L.proc },
        { "libwayland-client.so.0", "wl_display_get_fd", &L.fd },
        { "libwayland-client.so.0", "wl_display_roundtrip", &L.roundtrip },
        { "libwayland-client.so.0", "wl_display_prepare_read", &L.prepare },
        { "libwayland-client.so.0", "wl_display_read_events", &L.read },
        { "libwayland-client.so.0", "wl_display_dispatch_pending", &L.pending },
        { "libwayland-client.so.0", "wl_display_flush", &L.flush },
        { "libwayland-client.so.0", "wl_display_cancel_read", &L.cancel },
        { "libwayland-client.so.0", "wl_proxy_add_listener", &L.listen },
        { "libwayland-client.so.0", "wl_proxy_destroy", &L.destroy },
        { "libwayland-client.so.0", "wl_proxy_marshal", &L.send },
        { "libwayland-client.so.0", "wl_proxy_marshal_flags", &L.make },
        { "libwayland-client.so.0", "wl_callback_interface", &L.callback },
    };
    int missing = 0;
    for (unsigned i = 0; i < sizeof wanted / sizeof *wanted; i++) {
        void *lib = dlopen(wanted[i].lib, RTLD_NOW), *found = lib ? dlsym(lib, wanted[i].name) : NULL;
        if (!found) {
            SAY("%s is missing in %s", wanted[i].name, wanted[i].lib);
            missing++;
        }
        memcpy(wanted[i].to, &found, sizeof found);
    }
    return !missing;
}

static int conflict(int handle, int type, void *request, void *data)
{
    (void)handle, (void)type, (void)request, (void)data;
    SAY("the TV wants the second scaler back");
    P.stop = 1;
    return 1;
}

/* Waits, and sees to the messages that come meanwhile. */
static void pump(int64_t until)
{
    void *display = *(void **)wayland;
    do {
        while (L.prepare(display))
            L.pending(display);
        L.flush(display);
        int64_t left = until - now_ns();
        struct pollfd wait = { L.fd(display), POLLIN, 0 };
        poll(&wait, 1, left > 1500000 ? (int)((left - 500000) / 1000000) : 0);
        if (wait.revents & POLLIN)
            L.read(display);
        else
            L.cancel(display);
        L.pending(display);
    } while (until - now_ns() > 1500000 && !P.stop);
    int64_t left = until - now_ns();
    if (left > 0 && !P.stop)
        usleep((unsigned)(left / 1000));
}

/* An area of a picture in one colour, by the processor. */
static void fill(uint8_t *y, uint8_t *c, int left, int top, int w, int h, int luma, int u, int v)
{
    left = left < 0 ? 0 : left & ~1;
    top = top < 0 ? 0 : top & ~1;
    w = left + w > P.w ? P.w - left : w;
    h = top + h > P.h ? P.h - top : h;
    for (int line = top; line < top + h; line++)
        memset(y + line * STRIDE + left, luma, w);
    for (int line = top / 2; line < (top + h) / 2; line++)
        for (int x = left; x + 1 < left + w; x += 2) {
            uint8_t *at = c + line * STRIDE + x;
            at[0] = u;
            at[1] = v;
        }
}

static int both(int i, uint8_t **y, uint8_t **c)
{
    *y = L.map(B[i].y, 1, 2 | 1).at; /* the processor, reading and writing */
    *c = *y ? L.map(B[i].c, 1, 2 | 1).at : NULL;
    if (*y && !*c)
        L.unmap(B[i].y);
    return *y && *c && *y != (void *)-1 && *c != (void *)-1;
}

static void done_with(int i)
{
    L.unmap(B[i].y);
    L.unmap(B[i].c);
}

/* A frame at the very edge, 8 fields, a cross, a coloured block in each corner
 * and one white block per buffer number: shows size, line length and colours. */
static int still(int i)
{
    uint8_t *y, *c;
    if (!both(i, &y, &c))
        return 0;
    int w = P.w, h = P.h, block = w / 12;
    fill(y, c, 0, 0, w, h, 60, 150, 110);
    for (int k = 1; k < 8; k++)
        fill(y, c, w * k / 8, 0, 4, h, 110, 128, 128);
    fill(y, c, 0, h / 2 - 2, w, 4, 235, 128, 128);
    fill(y, c, w / 2 - 2, 0, 4, h, 235, 128, 128);
    fill(y, c, 0, 0, w, 8, 235, 128, 128);
    fill(y, c, 0, h - 8, w, 8, 235, 128, 128);
    fill(y, c, 0, 0, 8, h, 235, 128, 128);
    fill(y, c, w - 8, 0, 8, h, 235, 128, 128);
    fill(y, c, 40, 40, block, block, 63, 102, 240);                 /* red */
    fill(y, c, w - 40 - block, 40, block, block, 173, 42, 26);      /* green */
    fill(y, c, 40, h - 40 - block, block, block, 32, 240, 118);     /* blue */
    fill(y, c, w - 40 - block, h - 40 - block, block, block, 219, 16, 138); /* yellow */
    for (int k = 0; k <= i; k++)
        fill(y, c, w / 2 + 40 + k * 100, h / 2 - 120, 60, 60, 235, 128, 128);
    done_with(i);
    return 1;
}

static const char VERTEX[] =
    "#version 300 es\n"
    "void main() {\n"
    "  vec2 p = vec2(float((gl_VertexID << 1) & 2), float(gl_VertexID & 2));\n"
    "  gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0);\n"
    "}\n";
/* The box, and above it one that counts its rounds. */
static const char FRAGMENT[] =
    "#version 300 es\n"
    "#extension GL_EXT_YUV_target : require\n"
    "precision highp float;\n"
    "uniform vec4 at;\n" /* left edge of both boxes, their width, the picture's height */
    "layout(yuv) out vec4 yuv;\n"
    "void main() {\n"
    "  float up = at.w - gl_FragCoord.y;\n"
    "  float left = up > 20.0 && up < 120.0 ? at.x : up > 140.0 && up < 240.0 ? at.y : -1e4;\n"
    "  bool box = gl_FragCoord.x > left && gl_FragCoord.x < left + at.z;\n"
    "  yuv = vec4(box ? vec3(235.0, 128.0, 128.0) : vec3(60.0, 150.0, 110.0), 255.0) / 255.0;\n"
    "}\n";

static unsigned program;

static void place_boxes(int number, int *box, int *round)
{
    *box = number % 24 * (P.w / 24);
    *round = number / 24 % 14 * (P.w / 24);
}

static void draw_gpu(int i, int number)
{
    int box, round;
    place_boxes(number, &box, &round);
    GL(void, BindFramebuffer, unsigned, unsigned)(0x8D40, B[i].frame);
    GL(void, Viewport, int, int, int, int)(0, 0, P.w, P.h);
    GL(void, UseProgram, unsigned)(program);
    GL(void, Uniform4f, int, float, float, float, float)
    (GL(int, GetUniformLocation, unsigned, const char *)(program, "at"), box, round, P.w / 24, P.h);
    GL(void, DrawArrays, unsigned, int, int)(4, 0, 3);
    void *fence = GL(void *, FenceSync, unsigned, unsigned)(0x9117, 0);
    if (fence) {
        GL(unsigned, ClientWaitSync, void *, unsigned, uint64_t)(fence, 1, 100000000);
        GL(void, DeleteSync, void *)(fence);
    }
}

static void draw_cpu(int i, int number)
{
    uint8_t *y, *c;
    int box, round;
    place_boxes(number, &box, &round);
    if (!both(i, &y, &c))
        return;
    fill(y, c, 0, P.h - 240, P.w, 220, 60, 150, 110);
    fill(y, c, box, P.h - 120, P.w / 24, 100, 235, 128, 128);
    fill(y, c, round, P.h - 240, P.w / 24, 100, 235, 128, 128);
    done_with(i);
}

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
    GL(void, AttachShader, unsigned, unsigned)(program, made);
    GL(void, DeleteShader, unsigned)(made);
    return ok;
}

/* Lets the graphics chip draw into the buffers, and checks in memory that it
 * landed where the plane will read it. */
static int gpu_ready(void *display)
{
    void *(*image)(void *, void *, unsigned, void *, const int *) = (void *)L.proc("eglCreateImageKHR");
    static const int kept[] = { 0x30D2, 1, 0x3038 };
    for (int i = 0; i < BUFFERS; i++) {
        struct layout layout = { P.w, P.h, NV12, 12, 0, 2, { { 0 } }, { 0 } };
        layout.plane[0].size = STRIDE * LINES;
        layout.plane[1].size = STRIDE * LINES / 2;
        layout.plane[0].stride = layout.plane[1].stride = STRIDE;
        layout.size = layout.plane[0].size + layout.plane[1].size;
        void *parts[2] = { B[i].y, B[i].c };
        B[i].surface = L.wrap(&layout, parts, 2);
        B[i].image = B[i].surface && image ? image(display, NULL, 0x32A1, B[i].surface, kept) : NULL;
        if (!B[i].image) {
            SAY("step 6: buffer %d is no image for the graphics chip (surface %p)", i, B[i].surface);
            return 0;
        }
        GL(void, GenTextures, int, unsigned *)(1, &B[i].texture);
        GL(void, BindTexture, unsigned, unsigned)(EXTERNAL, B[i].texture);
        GL(void, EGLImageTargetTexture2DOES, unsigned, void *)(EXTERNAL, B[i].image);
        GL(void, GenFramebuffers, int, unsigned *)(1, &B[i].frame);
        GL(void, BindFramebuffer, unsigned, unsigned)(0x8D40, B[i].frame);
        GL(void, FramebufferTexture2D, unsigned, unsigned, unsigned, unsigned, int)
        (0x8D40, 0x8CE0, EXTERNAL, B[i].texture, 0);
        unsigned status = GL(unsigned, CheckFramebufferStatus, unsigned)(0x8D40);
        if (status != 0x8CD5) {
            SAY("step 6: the graphics chip cannot draw into buffer %d (%x)", i, status);
            return 0;
        }
    }
    program = GL(unsigned, CreateProgram, void)();
    int linked = shader(0x8B31, VERTEX) & shader(0x8B30, FRAGMENT);
    if (linked) {
        GL(void, LinkProgram, unsigned)(program);
        GL(void, GetProgramiv, unsigned, unsigned, int *)(program, 0x8B82, &linked);
    }
    if (!linked)
        return 0;
    draw_gpu(1, 5);
    unsigned error = GL(unsigned, GetError, void)();
    uint8_t *y, *c;
    if (!both(1, &y, &c))
        return 0;
    int box = 5 * (P.w / 24) + P.w / 48, line = P.h - 60;
    int in = y[line * STRIDE + box], out = y[line * STRIDE + box + P.w / 2], top = y[2 * STRIDE + 2];
    int u = c[2], v = c[3], last = y[(P.h - 2) * STRIDE + P.w - 2];
    done_with(1);
    int right = abs(in - 235) < 4 && abs(out - 60) < 4 && abs(top - 60) < 4 && abs(last - 60) < 4 &&
                abs(u - 150) < 4 && abs(v - 110) < 4;
    SAY("step 6: drawn by the graphics chip, read from memory: box %d (235), beside it %d, first %d, last %d (60), "
        "colour %d %d (150 110), GL error %x -> %s", in, out, top, last, u, v, error,
        right ? "right" : "WRONG");
    return right && !error;
}

static void gpu_end(void *display)
{
    fn_i destroy_image = L.proc ? (fn_i)L.proc("eglDestroyImageKHR") : NULL;
    for (int i = 0; i < BUFFERS; i++) {
        if (B[i].frame)
            GL(void, DeleteFramebuffers, int, const unsigned *)(1, &B[i].frame);
        if (B[i].texture)
            GL(void, DeleteTextures, int, const unsigned *)(1, &B[i].texture);
        if (B[i].image && destroy_image)
            destroy_image(display, B[i].image);
        B[i].frame = B[i].texture = 0;
        B[i].image = NULL;
    }
    if (program)
        GL(void, DeleteProgram, unsigned)(program);
    program = 0;
}

/* What the window system says about the pictures. */
static struct { int64_t given; int took, slow, times[7]; uint32_t last; int64_t worst; } S;

static void picked_up(void *data, void *callback, uint32_t time)
{
    (void)data;
    L.destroy(callback);
    int64_t after = (now_ns() - S.given) / 1000000;
    if (S.last) {
        int gap = (int)lround((uint32_t)(time - S.last) / 16.667);
        S.times[gap < 0 ? 0 : gap > 6 ? 6 : gap]++;
    }
    S.last = time;
    S.took++;
    S.slow += after > 25;
    if (after > S.worst)
        S.worst = after;
}
static void (*const on_pick_up[])(void *, void *, uint32_t) = { picked_up };

static void keep(int buffer)
{
    (void)buffer; /* the library would look for it in its own queue */
}

static void show(int buffer)
{
    void *surface = *(void **)(wayland + 40), *display = *(void **)wayland;
    BUSY(buffer) = 1;
    L.send(surface, 1, BUFFER(buffer), 0, 0);
    L.send(surface, 2, 0, 0, P.w, P.h);
    L.listen(L.make(surface, 3, L.callback, 1, 0, NULL), on_pick_up, NULL);
    S.given = now_ns();
    L.send(surface, 6);
    L.flush(display);
}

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
} D;

static int64_t property(int card, uint32_t id, uint32_t kind, const char *name)
{
    int64_t value = -1;
    struct props *all = D.props(card, id, kind);
    for (uint32_t i = 0; all && i < all->count; i++) {
        struct prop *p = D.prop(card, all->ids[i]);
        if (p && !strncmp(p->name, name, sizeof p->name))
            value = (int64_t)all->values[i];
        if (p)
            D.free_prop(p);
    }
    if (all)
        D.free_props(all);
    return value;
}

/* Which picture the display has on its two video planes. Only reads. True when
 * the second one shows a picture, which can only be ours. `order` gets which of
 * them is on top: 0 the second, 2 the main one, -1 unknown. Also for
 * video_path.c. Without `when` it only logs what fails. */
int fluxa_on_second_plane(const char *when, int *on_top)
{
    static const char *const names[] = {
        "drmModeGetPlaneResources", "drmModeFreePlaneResources", "drmModeGetPlane", "drmModeFreePlane",
        "drmModeObjectGetProperties", "drmModeFreeObjectProperties", "drmModeGetProperty",
        "drmModeFreeProperty", "drmSetClientCap",
    };
    void *lib = dlopen("libdrm.so.2", RTLD_NOW);
    int missing = !lib;
    for (unsigned i = 0; lib && i < sizeof names / sizeof *names; i++) {
        void *f = dlsym(lib, names[i]);
        missing += !f;
        memcpy((char *)&D + i * sizeof f, &f, sizeof f);
    }
    int card = open("/dev/dri/card0", O_RDWR | O_CLOEXEC);
    if (missing || card < 0) {
        SAY("%s: cannot look at the planes (%d missing, card %d)", when ? when : "check", missing, card);
        if (card >= 0)
            close(card);
        return 0;
    }
    D.cap(card, 2, 1); /* all planes */
    D.cap(card, 3, 1); /* and all properties */
    uint32_t id[2] = { 0, 0 }, picture[2] = { 0, 0 }, crtc = 0;
    int64_t order = -1;
    struct plane_list *list = D.list(card);
    for (uint32_t i = 0; list && i < list->count; i++) {
        struct plane *p = D.plane(card, list->ids[i]);
        if (!p)
            continue;
        int64_t type = property(card, p->id, 0xeeeeeeee, "plane_type");
        if (type == MAIN_VIDEO || type == SECOND_VIDEO) {
            int which = type == SECOND_VIDEO;
            id[which] = p->id;
            picture[which] = p->crtc ? p->fb : 0;
            if (p->crtc)
                crtc = p->crtc;
        }
        D.free_plane(p);
    }
    if (list)
        D.free_list(list);
    if (crtc)
        order = property(card, crtc, 0xcccccccc, "dp_order");
    close(card);
    if (when)
        SAY("%s: main plane %u has picture %u, second plane %u has picture %u, order %lld (0 second on top, 2 main)",
            when, id[0], picture[0], id[1], picture[1], (long long)order);
    if (on_top)
        *on_top = (int)order;
    return picture[1] != 0;
}

static int on_second_plane(const char *when)
{
    return fluxa_on_second_plane(when, NULL);
}

static int refresh(int card, uint32_t *number, int64_t *at)
{
    struct { uint32_t kind, sequence; long seconds, micros; } wait = { 1, 0, 0, 0 };
    if (card < 0 || ioctl(card, (3u << 30) | (sizeof wait << 16) | ('d' << 8) | 0x3a, &wait))
        return 0;
    *number = wait.sequence;
    *at = wait.seconds * 1000000000LL + wait.micros * 1000LL;
    return 1;
}

static void moving(int gpu)
{
    int card = open("/dev/dri/card0", O_RDWR | O_CLOEXEC);
    uint32_t first, start;
    int64_t from;
    if (!refresh(card, &first, &from)) {
        SAY("step 8: no refresh times from the display");
        goto end;
    }
    start = first;
    double period = 1e9 / 60;
    int64_t began = now_ns(), told = began, drawing = 0;
    int number = 0, buffer = 0, late = 0, none_free = 0, watched = 0, pictures = 0;
    memset(&S, 0, sizeof S);
    for (; !P.stop; number++) {
        /* Refresh by refresh from the start: 2.5025 of them per picture. */
        uint32_t now, slot;
        int64_t at;
        if (!refresh(card, &now, &at))
            break;
        if (now - first > 600) {
            double each = (double)(at - from) / (now - first);
            if (each > 6e6 && each < 45e6)
                period = each;
        }
        slot = start + 6 + (uint32_t)floor(number * (1001e6 / 24) / period + 0.25);
        int64_t due = at + (int64_t)((int32_t)(slot - now) * period) + INTO_REFRESH;
        int next = (buffer + 1) % BUFFERS;
        for (int tries = 0; BUSY(next) && tries < 15 && !P.stop; tries++)
            pump(now_ns() + 2000000);
        if (BUSY(next)) {
            none_free++;
            pump(due);
            continue;
        }
        int64_t draw_from = now_ns();
        (gpu ? draw_gpu : draw_cpu)(next, number);
        drawing += now_ns() - draw_from;
        if (now_ns() > due)
            late++;
        else
            pump(due);
        if (P.stop)
            break;
        show(buffer = next);
        pictures++;
        if (!watched && now_ns() - began > 1000000000LL) {
            /* Its lines say "planes:": both planes with their pictures, order and settings. */
            fluxa_plane_watch();
            watched = 1;
        }
        if (now_ns() - told > 10000000000LL) {
            SAY("step 8: %d pictures in %.1f s, %d late, %d times none free | the window system took %d, "
                "refreshes from one to the next 0/1/2/3/4/5/6+: %d/%d/%d/%d/%d/%d/%d, %d later than 25 ms, "
                "worst %lld ms | %.1f ms to draw one, by the %s | GL error %x",
                pictures, (now_ns() - told) / 1e9, late, none_free, S.took, S.times[0], S.times[1], S.times[2],
                S.times[3], S.times[4], S.times[5], S.times[6], S.slow, (long long)S.worst,
                pictures ? drawing / 1e6 / pictures : 0, gpu ? "graphics chip" : "processor",
                gpu ? GL(unsigned, GetError, void)() : 0);
            if (!on_second_plane("step 8")) {
                SAY("step 8: our pictures are no longer on the second plane, over");
                break;
            }
            told = now_ns();
            pictures = late = none_free = 0;
            drawing = 0;
            uint32_t last = S.last;
            memset(&S, 0, sizeof S);
            S.last = last;
        }
    }
end:
    if (card >= 0)
        close(card);
}

static void show_all(void)
{
    char **data = L.global();
    wayland = data[1];
    void *surface = NULL, *display = NULL, *context = NULL;
    L.egl_data(&surface, &display, &context);
    for (int i = 0; i < BUFFERS; i++) {
        volatile int32_t *about = *(volatile int32_t **)(wayland + 160 + 24 * i);
        if (!BUFFER(i) || !about || about[0] != 9 || about[12] != i || about[149] != 0x1234abcd) {
            SAY("step 5: the library's buffer %d looks different, not used", i);
            return;
        }
    }
    L.on_release(wayland, keep);
    L.crop(0, 0, P.w, P.h); /* our lines are as long as the plane's; see video_path.c */
    L.geometry(0, 0, P.w, P.h);
    int gpu = gpu_ready(display);
    for (int i = 0; i < BUFFERS; i++)
        if (!still(i)) {
            SAY("step 7: buffer %d cannot be written", i);
            goto end;
        }
    if (on_second_plane("before ours")) {
        SAY("step 7: something else is on the second plane already, over");
        goto end;
    }
    memset(&S, 0, sizeof S);
    show(0);
    L.roundtrip(*(void **)wayland);
    L.mute(0);
    pump(now_ns() + 200000000);
    if (!on_second_plane("step 7")) {
        SAY("step 7: our picture is NOT on the second plane, over");
        goto end;
    }
    SAY("step 7: still test picture is on the second plane, for 8 s");
    pump(now_ns() + 8000000000LL);
    SAY("step 7: the window system took it %d times, after %lld ms", S.took, (long long)S.worst);
    if (!P.stop && !S.took)
        SAY("step 7: not taken, no moving pictures");
    else if (!P.stop) {
        SAY("step 8: moving box, drawn by the %s, until the video closes", gpu ? "graphics chip" : "processor");
        moving(gpu);
    }
    L.roundtrip(*(void **)wayland);
end:
    gpu_end(display);
}

static void *run(void *unused)
{
    (void)unused;
    pthread_setname_np(pthread_self(), "plane-2");
    int handle = 0, registered = -1, allocated = -1, opened = -1, made = 0;
    static int32_t request[64], given[512];
    void *bufmgr = NULL;
    memset(request, 0, sizeof request);
    memset(given, 0, sizeof given);
    memset(B, 0, sizeof B);
    SAY("step 1: %dx%d, below window %u", P.w, P.h, P.parent);
    if (!load())
        goto end;
    registered = L.sign_up(conflict, NULL, &handle, NULL);
    request[0] = 1;
    request[1] = SECOND_SCALER;
    request[21] = 2;
    if (!registered)
        allocated = L.take(handle, request, given);
    int device = !allocated ? L.device(given[1]) : -1;
    SAY("step 2: registered %d, second scaler %d, id %d, device %d (18 is the second plane)", registered,
        allocated, given[1], device);
    if (allocated || device != SECOND_PLANE)
        goto end;
    bufmgr = L.bufmgr(-1);
    for (int i = 0; bufmgr && i < BUFFERS; i++) {
        /* The TV's own player asks for the second plane's memory this way: bit
         * 27 the second plane, then the number, then Y or colour. */
        B[i].y = L.allocate(bufmgr, STRIDE * LINES, (i | 8) << 24 | 0x210000);
        B[i].c = L.allocate(bufmgr, STRIDE * LINES / 2, (i | 8) << 24 | 0x310000);
        SAY("step 3: buffer %d: Y %p (%d bytes), colour %p (%d bytes)", i, B[i].y, B[i].y ? L.size(B[i].y) : 0,
            B[i].c, B[i].c ? L.size(B[i].c) : 0);
        made += B[i].y && B[i].c;
    }
    if (made < BUFFERS)
        goto end;
    SAY("step 4: for 5 s nothing of ours: is the decoder's own picture on the screen now?");
    for (int i = 0; i < 100 && !P.stop; i++)
        usleep(50000);
    if (P.stop)
        goto end;
    /* The library points EGL at its own platform for the whole process. */
    const char *platform = getenv("EGL_PLATFORM");
    char *before = platform ? strdup(platform) : NULL;
    opened = L.init(P.parent, SECOND_NUMBER, P.w, P.h);
    if (before)
        setenv("EGL_PLATFORM", before, 1);
    else
        unsetenv("EGL_PLATFORM");
    free(before);
    SAY("step 5: surface below the window for the second plane: %d", opened);
    if (!opened) {
        show_all();
        L.finish();
    }
end:
    P.state = -1;
    for (int i = 0; i < BUFFERS; i++) {
        if (B[i].surface)
            L.unwrap(B[i].surface);
        if (B[i].y)
            L.unref(B[i].y);
        if (B[i].c)
            L.unref(B[i].c);
    }
    memset(B, 0, sizeof B);
    if (bufmgr)
        L.end_bufmgr(bufmgr);
    int back = -1;
    if (!allocated) {
        memset(request, 0, sizeof request);
        request[0] = 1;
        request[1] = given[1];
        back = L.give(handle, request);
    }
    if (!registered)
        L.leave(handle);
    SAY("over, everything given back (scaler %d)", back);
    return NULL;
}

int fluxa_plane2_start(void *window, int w, int h)
{
    if (P.running)
        return 0;
    void *wl2 = dlopen("libecore_wl2.so.1", RTLD_NOW);
    unsigned (*id_of)(void *) = wl2 ? (unsigned (*)(void *))dlsym(wl2, "ecore_wl2_window_resource_id_get") : NULL;
    P.parent = id_of ? id_of(window) : 0;
    P.w = w;
    P.h = h;
    P.stop = 0;
    P.state = 1;
    if (!P.parent || w > STRIDE || h > LINES || pthread_create(&P.thread, NULL, run, NULL)) {
        SAY("not started, window %u, %dx%d", P.parent, w, h);
        return 0;
    }
    P.running = 1;
    return 1;
}

int fluxa_plane2_working(void)
{
    return P.running && P.state > 0;
}

void fluxa_plane2_stop(void)
{
    if (!P.running)
        return;
    P.stop = 1;
    pthread_join(P.thread, NULL);
    P.running = 0;
}
