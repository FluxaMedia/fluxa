/* Which picture the display has on the TV's two video planes, asked from its driver.
 *
 * The window system knows the planes by number: 0 main, 1 second. Anything it does not
 * know lands on the main plane, so video_path.c looks here whether its picture is really
 * on the second one. */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <fcntl.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>

#define SAY(...) (fprintf(stderr, "plane 2: " __VA_ARGS__), fputc('\n', stderr))
/* The display driver's property plane_type. */
#define MAIN_VIDEO 5
#define SECOND_VIDEO 6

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
