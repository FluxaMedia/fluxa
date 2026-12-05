#define _GNU_SOURCE
#include <dlfcn.h>
#include <elf.h>
#include <errno.h>
#include <fcntl.h>
#include <link.h>
#include <linux/videodev2.h>
#include <pthread.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <sys/uio.h>
#include <sys/syscall.h>
#include <sys/time.h>
#include <unistd.h>

static FILE *out;
static pthread_mutex_t mu = PTHREAD_MUTEX_INITIALIZER;
static struct timeval t0;

static void say(const char *fmt, ...)
{
    struct timeval t;
    va_list ap;
    if (!out)
        return;
    gettimeofday(&t, NULL);
    pthread_mutex_lock(&mu);
    fprintf(out, "%ld.%03ld [%lx] ", (long)(t.tv_sec - t0.tv_sec), (long)(t.tv_usec / 1000), (unsigned long)pthread_self() & 0xffff);
    va_start(ap, fmt);
    vfprintf(out, fmt, ap);
    va_end(ap);
    fputc('\n', out);
    fflush(out);
    pthread_mutex_unlock(&mu);
}

static const char *fcc(uint32_t v, char *b)
{
    b[0] = v & 0xff;
    b[1] = (v >> 8) & 0xff;
    b[2] = (v >> 16) & 0xff;
    b[3] = v >> 24;
    b[4] = 0;
    return b;
}

static void hex(const void *p, size_t n, char *b)
{
    const unsigned char *c = p;
    size_t i;
    for (i = 0; i < n; i++)
        sprintf(b + i * 2, "%02x", c[i]);
    b[n * 2] = 0;
}

static void describe_fmt(const char *tag, struct v4l2_format *f)
{
    char a[8];
    if (V4L2_TYPE_IS_MULTIPLANAR(f->type)) {
        struct v4l2_pix_format_mplane *m = &f->fmt.pix_mp;
        say("  %s type=%u %ux%u %s planes=%u field=%u cs=%u p0(size=%u bpl=%u) p1(size=%u bpl=%u) flags=%u", tag, f->type, m->width, m->height,
            fcc(m->pixelformat, a), m->num_planes, m->field, m->colorspace, m->plane_fmt[0].sizeimage, m->plane_fmt[0].bytesperline,
            m->plane_fmt[1].sizeimage, m->plane_fmt[1].bytesperline, m->flags);
    } else {
        struct v4l2_pix_format *s = &f->fmt.pix;
        say("  %s type=%u %ux%u %s field=%u bpl=%u size=%u cs=%u priv=0x%x", tag, f->type, s->width, s->height, fcc(s->pixelformat, a), s->field,
            s->bytesperline, s->sizeimage, s->colorspace, s->priv);
    }
}

static void describe_buf(const char *tag, struct v4l2_buffer *b)
{
    say("  %s type=%u idx=%u mem=%u flags=0x%x bytesused=%u len=%u field=%u ts=%ld.%06ld seq=%u off/ptr=0x%lx", tag, b->type, b->index, b->memory, b->flags,
        b->bytesused, b->length, b->field, (long)b->timestamp.tv_sec, (long)b->timestamp.tv_usec, b->sequence, (unsigned long)b->m.userptr);
    if (V4L2_TYPE_IS_MULTIPLANAR(b->type) && b->m.planes) {
        unsigned i;
        for (i = 0; i < b->length && i < 4; i++)
            say("    plane%u bytesused=%u len=%u off/fd=0x%lx data_off=%u", i, b->m.planes[i].bytesused, b->m.planes[i].length,
                (unsigned long)b->m.planes[i].m.userptr, b->m.planes[i].data_offset);
    }
}

static const char *name(unsigned long r)
{
    switch (r) {
    case VIDIOC_QUERYCAP: return "QUERYCAP";
    case VIDIOC_ENUM_FMT: return "ENUM_FMT";
    case VIDIOC_G_FMT: return "G_FMT";
    case VIDIOC_S_FMT: return "S_FMT";
    case VIDIOC_TRY_FMT: return "TRY_FMT";
    case VIDIOC_REQBUFS: return "REQBUFS";
    case VIDIOC_QUERYBUF: return "QUERYBUF";
    case VIDIOC_QBUF: return "QBUF";
    case VIDIOC_DQBUF: return "DQBUF";
    case VIDIOC_EXPBUF: return "EXPBUF";
    case VIDIOC_STREAMON: return "STREAMON";
    case VIDIOC_STREAMOFF: return "STREAMOFF";
    case VIDIOC_G_CTRL: return "G_CTRL";
    case VIDIOC_S_CTRL: return "S_CTRL";
    case VIDIOC_G_EXT_CTRLS: return "G_EXT_CTRLS";
    case VIDIOC_S_EXT_CTRLS: return "S_EXT_CTRLS";
    case VIDIOC_DQEVENT: return "DQEVENT";
    case VIDIOC_SUBSCRIBE_EVENT: return "SUBSCRIBE_EVENT";
    case VIDIOC_G_CROP: return "G_CROP";
    case VIDIOC_G_SELECTION: return "G_SELECTION";
    case VIDIOC_DECODER_CMD: return "DECODER_CMD";
    case VIDIOC_CREATE_BUFS: return "CREATE_BUFS";
    case VIDIOC_G_PARM: return "G_PARM";
    case VIDIOC_S_PARM: return "S_PARM";
    }
    return NULL;
}

static int quiet_count;
static int vendor_count;

static int safe_pipe[2] = { -1, -1 };

static int safe_read(const void *p, void *dst, size_t n)
{
    if (safe_pipe[0] < 0 && pipe(safe_pipe))
        return 0;
    if (write(safe_pipe[1], p, n) != (ssize_t)n)
        return 0;
    return read(safe_pipe[0], dst, n) == (ssize_t)n;
}

static void dump_pointees(const char *tag, unsigned long req, void *arg)
{
    uint32_t *w = arg;
    unsigned n = _IOC_SIZE(req) / 4, i;
    unsigned char buf[256];
    char h[1100];
    for (i = 0; i < n; i++) {
        if (w[i] < 0x10000000u || w[i] >= 0xc0000000u)
            continue;
        if (!safe_read((void *)(uintptr_t)w[i], buf, 64))
            continue;
        hex(buf, 64, h);
        say("    %s word%u ptr=0x%x: %s", tag, i, w[i], h);
        {
            uint32_t *inner = (uint32_t *)buf;
            unsigned j;
            unsigned char b2[256];
            for (j = 0; j < 4; j++) {
                if (inner[j] < 0x10000000u || inner[j] >= 0xc0000000u)
                    continue;
                if (!safe_read((void *)(uintptr_t)inner[j], b2, 256))
                    continue;
                hex(b2, 256, h);
                say("      %s word%u[%u] ptr=0x%x: %s", tag, i, j, inner[j], h);
            }
        }
    }
}

static int is_vendor(unsigned long req)
{
    return _IOC_TYPE(req) == 'd' && _IOC_NR(req) >= 0x40 && _IOC_NR(req) < 0xa0;
}

static int hook_ioctl(int fd, unsigned long req, void *arg)
{
    char h[1100];
    const char *n = name(req);
    int before = 1;
    int r;
    int e;

    if (req == VIDIOC_DQBUF || req == VIDIOC_DQEVENT)
        before = 0;
    if (before) {
        if (req == VIDIOC_S_FMT || req == VIDIOC_TRY_FMT)
            describe_fmt("in", arg);
        else if (req == VIDIOC_QBUF && quiet_count < 400)
            describe_buf("in", arg);
        else if (req == VIDIOC_S_CTRL) {
            struct v4l2_control *c = arg;
            say("  in id=0x%x value=%d", c->id, c->value);
        } else if (req == VIDIOC_S_EXT_CTRLS || req == VIDIOC_G_EXT_CTRLS) {
            struct v4l2_ext_controls *c = arg;
            unsigned i;
            say("  in which=0x%x count=%u", c->which, c->count);
            for (i = 0; i < c->count && i < 8; i++) {
                say("    ctrl id=0x%x size=%u value=%d value64=%lld", c->controls[i].id, c->controls[i].size, c->controls[i].value,
                    (long long)c->controls[i].value64);
                if (c->controls[i].size && c->controls[i].ptr) {
                    hex(c->controls[i].ptr, c->controls[i].size > 64 ? 64 : c->controls[i].size, h);
                    say("      payload %s", h);
                }
            }
        }
    }
    {
        static int cmd9;
        int want = is_vendor(req) && (vendor_count < 60 || (_IOC_NR(req) == 0x59 && *(uint32_t *)arg == 9 && cmd9 < 6));
        if (want) {
            say("vendor nr=0x%x arg words %08x %08x %08x %08x %08x %08x", _IOC_NR(req), ((uint32_t *)arg)[0], ((uint32_t *)arg)[1], ((uint32_t *)arg)[2],
                ((uint32_t *)arg)[3], ((uint32_t *)arg)[4], ((uint32_t *)arg)[5]);
            dump_pointees("in", req, arg);
        }
        r = syscall(SYS_ioctl, fd, req, arg);
        e = errno;
        if (want) {
            dump_pointees("out", req, arg);
            vendor_count++;
            if (_IOC_NR(req) == 0x59 && *(uint32_t *)arg == 9)
                cmd9++;
        }
    }
    if (req == VIDIOC_DQBUF && r != 0 && e == EAGAIN)
        goto done;
    if (quiet_count < 400 || (req != VIDIOC_QBUF && req != VIDIOC_DQBUF)) {
        if (n)
            say("ioctl fd=%d %s -> %d errno=%d", fd, n, r, r ? e : 0);
        else {
            hex(arg, _IOC_SIZE(req) > 64 ? 64 : _IOC_SIZE(req), h);
            say("ioctl fd=%d req=0x%lx (type '%c' nr=%u size=%u dir=%u) -> %d errno=%d arg=%s", fd, req, (int)_IOC_TYPE(req), _IOC_NR(req), _IOC_SIZE(req),
                _IOC_DIR(req), r, r ? e : 0, h);
        }
    }
    if (r == 0) {
        if (req == VIDIOC_G_FMT || req == VIDIOC_S_FMT || req == VIDIOC_TRY_FMT)
            describe_fmt("out", arg);
        else if (req == VIDIOC_REQBUFS) {
            struct v4l2_requestbuffers *q = arg;
            say("  out type=%u count=%u memory=%u", q->type, q->count, q->memory);
        } else if (req == VIDIOC_EXPBUF) {
            struct v4l2_exportbuffer *x = arg;
            say("  out type=%u idx=%u plane=%u flags=0x%x fd=%d", x->type, x->index, x->plane, x->flags, x->fd);
        } else if (req == VIDIOC_QUERYBUF || (req == VIDIOC_DQBUF && quiet_count < 400))
            describe_buf("out", arg);
        else if (req == VIDIOC_G_CTRL) {
            struct v4l2_control *c = arg;
            say("  out id=0x%x value=%d", c->id, c->value);
        } else if (req == VIDIOC_DQEVENT) {
            struct v4l2_event *ev = arg;
            hex(ev->u.data, 16, h);
            say("  out event type=0x%x id=%u data=%s", ev->type, ev->id, h);
        } else if (req == VIDIOC_SUBSCRIBE_EVENT) {
            struct v4l2_event_subscription *s = arg;
            say("  in event type=0x%x id=%u flags=%u", s->type, s->id, s->flags);
        } else if (req == VIDIOC_STREAMON || req == VIDIOC_STREAMOFF) {
            say("  type=%d", *(int *)arg);
        } else if (req == VIDIOC_G_SELECTION) {
            struct v4l2_selection *s = arg;
            say("  out sel type=%u target=%u %dx%d+%d+%d", s->type, s->target, s->r.width, s->r.height, s->r.left, s->r.top);
        }
    }
    if (req == VIDIOC_QBUF || req == VIDIOC_DQBUF)
        quiet_count++;
done:
    errno = e;
    return r;
}

static int hook_open64(const char *path, int flags, ...)
{
    va_list ap;
    int mode = 0;
    int r;
    int e;
    va_start(ap, flags);
    if (flags & O_CREAT)
        mode = va_arg(ap, int);
    va_end(ap);
    r = open(path, flags, mode);
    e = errno;
    say("open64 %s flags=0x%x -> %d errno=%d", path, flags, r, r < 0 ? e : 0);
    errno = e;
    return r;
}

static void *hook_mmap64(void *addr, size_t len, int prot, int flags, int fd, off_t off)
{
    void *r = mmap(addr, len, prot, flags, fd, off);
    say("mmap64 len=%zu prot=%d flags=0x%x fd=%d off=0x%lx -> %p", len, prot, flags, fd, (unsigned long)off, r);
    return r;
}

static int patch_one(struct link_map *lm)
{
    ElfW(Dyn) *d;
    ElfW(Rel) *rel = NULL;
    ElfW(Sym) *sym = NULL;
    const char *str = NULL;
    size_t relsz = 0;
    size_t i;
    int patched = 0;

    for (d = lm->l_ld; d->d_tag != DT_NULL; d++) {
        if (d->d_tag == DT_JMPREL)
            rel = (ElfW(Rel) *)d->d_un.d_ptr;
        else if (d->d_tag == DT_PLTRELSZ)
            relsz = d->d_un.d_val;
        else if (d->d_tag == DT_SYMTAB)
            sym = (ElfW(Sym) *)d->d_un.d_ptr;
        else if (d->d_tag == DT_STRTAB)
            str = (const char *)d->d_un.d_ptr;
    }
    if (!rel || !sym || !str)
        return -1;
    if ((uintptr_t)rel < lm->l_addr) {
        rel = (ElfW(Rel) *)((uintptr_t)rel + lm->l_addr);
        sym = (ElfW(Sym) *)((uintptr_t)sym + lm->l_addr);
        str += lm->l_addr;
    }
    for (i = 0; i < relsz / sizeof(ElfW(Rel)); i++) {
        const char *s = str + sym[ELF32_R_SYM(rel[i].r_info)].st_name;
        void **slot = (void **)(lm->l_addr + rel[i].r_offset);
        void *fn = NULL;
        if (!strcmp(s, "ioctl"))
            fn = (void *)hook_ioctl;
        else if (!strcmp(s, "open64") || !strcmp(s, "open"))
            fn = (void *)hook_open64;
        else if (!strcmp(s, "mmap64") || !strcmp(s, "mmap"))
            fn = (void *)hook_mmap64;
        if (!fn)
            continue;
        uintptr_t page = (uintptr_t)slot & ~(uintptr_t)4095;
        mprotect((void *)page, 8192, PROT_READ | PROT_WRITE);
        *slot = fn;
        patched++;
    }
    return patched;
}

static int only_video(int fd)
{
    char p[64], t[128];
    ssize_t n;
    snprintf(p, sizeof(p), "/proc/self/fd/%d", fd);
    n = readlink(p, t, sizeof(t) - 1);
    if (n <= 0)
        return 0;
    t[n] = 0;
    return !strncmp(t, "/dev/video", 10) || !strncmp(t, "/dev/dri", 8) || !strncmp(t, "/dev/scaler", 11) || !strncmp(t, "/dev/ga", 7);
}

static int filtered_ioctl(int fd, unsigned long req, void *arg)
{
    if (_IOC_TYPE(req) != 'V' && !only_video(fd))
        return syscall(SYS_ioctl, fd, req, arg);
    return hook_ioctl(fd, req, arg);
}

int v4ltrace_inline(const char *log)
{
    void *target = dlsym(RTLD_DEFAULT, "ioctl");
    uintptr_t a = (uintptr_t)target;
    uintptr_t page;

    gettimeofday(&t0, NULL);
    if (!out)
        out = fopen(log, "w");
    if (!target)
        return -1;
    page = (a & ~(uintptr_t)1) & ~(uintptr_t)4095;
    if (mprotect((void *)page, 8192, PROT_READ | PROT_WRITE | PROT_EXEC))
        return -2;
    if (a & 1) {
        uint16_t *t = (uint16_t *)(a & ~(uintptr_t)1);
        if (((uintptr_t)t & 3) == 0) {
            t[0] = 0xf8df;
            t[1] = 0xf000;
            *(uint32_t *)(t + 2) = (uint32_t)(uintptr_t)filtered_ioctl;
        } else {
            t[0] = 0xbf00;
            t[1] = 0xf8df;
            t[2] = 0xf000;
            *(uint32_t *)(t + 3) = (uint32_t)(uintptr_t)filtered_ioctl;
        }
    } else {
        uint32_t *w = (uint32_t *)a;
        w[0] = 0xe51ff004;
        w[1] = (uint32_t)(uintptr_t)filtered_ioctl;
    }
    __builtin___clear_cache((char *)page, (char *)page + 8192);
    say("inline hook on ioctl at %p (%s)", target, (a & 1) ? "thumb" : "arm");
    return 0;
}

int v4ltrace_install(const char *log, const char *libs)
{
    char buf[1024];
    char *save = NULL;
    char *tok;
    int total = 0;

    gettimeofday(&t0, NULL);
    if (!out)
        out = fopen(log, "w");
    strncpy(buf, libs, sizeof(buf) - 1);
    buf[sizeof(buf) - 1] = 0;
    for (tok = strtok_r(buf, ",", &save); tok; tok = strtok_r(NULL, ",", &save)) {
        void *h = dlopen(tok, RTLD_NOW | RTLD_GLOBAL);
        struct link_map *lm = NULL;
        int n;
        if (!h) {
            say("dlopen %s failed: %s", tok, dlerror());
            continue;
        }
        if (dlinfo(h, RTLD_DI_LINKMAP, &lm) != 0 || !lm) {
            say("dlinfo %s failed", tok);
            continue;
        }
        n = patch_one(lm);
        say("patched %s base=0x%lx slots=%d", tok, (unsigned long)lm->l_addr, n);
        if (n > 0)
            total += n;
    }
    return total;
}
