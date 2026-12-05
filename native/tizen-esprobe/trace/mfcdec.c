#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <linux/videodev2.h>
#include <poll.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <sys/time.h>
#include <unistd.h>

#define MFC_CID_A 0x991201
#define MFC_CID_B 0x991205
#define MFC_CID_C 0x991202
#define MFC_CID_LEVEL 0x991206
#define MFC_EXT_RESET 0xa20003
#define MFC_EXT_INIT 0xa20001
#define MFC_EXT_FRAME 0xa20014

static double now(void)
{
    struct timeval t;
    gettimeofday(&t, NULL);
    return t.tv_sec + t.tv_usec / 1e6;
}

static int xioctl(int fd, unsigned long req, void *arg, const char *what)
{
    int r = ioctl(fd, req, arg);
    if (r != 0 && errno != EAGAIN)
        printf("%s failed: %d %s\n", what, errno, strerror(errno));
    return r;
}

static int is_au_start(const uint8_t *p, size_t left, int hevc)
{
    if (left < 5 || p[0] || p[1])
        return 0;
    if (p[2] == 1)
        return hevc ? ((p[3] >> 1) & 0x3f) == 35 : (p[3] & 0x1f) == 9;
    if (p[2] == 0 && p[3] == 1 && left > 5)
        return hevc ? ((p[4] >> 1) & 0x3f) == 35 : (p[4] & 0x1f) == 9;
    return 0;
}

static void dump(const char *tag, const void *p, size_t n)
{
    const uint32_t *w = p;
    size_t i;
    printf("%s", tag);
    for (i = 0; i < n / 4; i++)
        printf(" %u", w[i]);
    printf("\n");
}

int main(int argc, char **argv)
{
    setvbuf(stdout, NULL, _IOLBF, 0);
    const char *dev, *path;
    uint32_t fourcc;
    int hevc, width, height, fd, pool_fd, max_frames;
    uint8_t *data;
    size_t size, *starts, units = 0, i;
    struct stat st;

    if (argc < 6) {
        printf("usage: mfcdec <dev> <h264|hevc> <file> <w> <h> [hold]\n");
        return 2;
    }
    dev = argv[1];
    hevc = !strcmp(argv[2], "hevc");
    fourcc = hevc ? V4L2_PIX_FMT_HEVC : V4L2_PIX_FMT_H264;
    path = argv[3];
    width = atoi(argv[4]);
    height = atoi(argv[5]);
    max_frames = argc > 6 ? atoi(argv[6]) : 0;

    int in = open(path, O_RDONLY);
    if (in < 0 || fstat(in, &st)) {
        printf("cannot open %s\n", path);
        return 1;
    }
    size = st.st_size;
    data = malloc(size + 64);
    if (read(in, data, size) != (ssize_t)size) {
        printf("short read\n");
        return 1;
    }
    close(in);
    memset(data + size, 0, 64);
    starts = malloc(sizeof(size_t) * (size / 16 + 2));
    for (i = 0; i + 5 < size; i++)
        if (is_au_start(data + i, size - i, hevc)) {
            starts[units++] = i;
            i += 4;
        }
    starts[units] = size;
    printf("units %zu\n", units);

    fd = open(dev, O_RDWR | O_NONBLOCK | O_CLOEXEC);
    if (fd < 0) {
        printf("open %s: %s\n", dev, strerror(errno));
        return 1;
    }

    struct v4l2_requestbuffers rb = { .count = 1, .type = V4L2_BUF_TYPE_VIDEO_CAPTURE_MPLANE, .memory = V4L2_MEMORY_MMAP };
    if (xioctl(fd, VIDIOC_REQBUFS, &rb, "reqbufs"))
        return 1;
    struct v4l2_exportbuffer eb = { .type = V4L2_BUF_TYPE_VIDEO_CAPTURE_MPLANE, .index = 0, .plane = 0 };
    if (xioctl(fd, VIDIOC_EXPBUF, &eb, "expbuf"))
        return 1;
    pool_fd = eb.fd;
    printf("pool fd %d\n", pool_fd);

    static const uint32_t events[] = { 0x8000001, 0x8000003, 0x8000006, 0x8000007, 0x8000008, 0x8000009, 0x800000a, 0x8000016 };
    for (i = 0; i < sizeof(events) / sizeof(events[0]); i++) {
        struct v4l2_event_subscription sub = { .type = events[i] };
        xioctl(fd, VIDIOC_SUBSCRIBE_EVENT, &sub, "subscribe");
    }

    struct v4l2_format f = { .type = V4L2_BUF_TYPE_VIDEO_OUTPUT };
    f.fmt.pix.pixelformat = fourcc;
    if (xioctl(fd, VIDIOC_S_FMT, &f, "s_fmt"))
        return 1;

    struct v4l2_control c = { .id = MFC_CID_A, .value = 6 };
    xioctl(fd, VIDIOC_S_CTRL, &c, "ctrl a");
    c.id = MFC_CID_B;
    c.value = 128;
    xioctl(fd, VIDIOC_S_CTRL, &c, "ctrl b");

    uint32_t init[10] = { 0, 0, (uint32_t)width, (uint32_t)height, 0x001e0000, 0x00010000, 1, 0, 0, 0 };
    struct v4l2_ext_control ec[2];
    memset(ec, 0, sizeof(ec));
    ec[0].id = MFC_EXT_RESET;
    ec[1].id = MFC_EXT_INIT;
    ec[1].size = sizeof(init);
    ec[1].ptr = init;
    struct v4l2_ext_controls ecs = { .which = 0xa20000, .count = 2, .controls = ec };
    xioctl(fd, VIDIOC_S_EXT_CTRLS, &ecs, "ext init");

    c.id = MFC_CID_C;
    c.value = 0;
    xioctl(fd, VIDIOC_S_CTRL, &c, "ctrl c");

    if (getenv("MFC_IN_REQBUFS")) {
        struct v4l2_requestbuffers irb = { .count = atoi(getenv("MFC_IN_REQBUFS")), .type = V4L2_BUF_TYPE_VIDEO_OUTPUT, .memory = V4L2_MEMORY_USERPTR };
        xioctl(fd, VIDIOC_REQBUFS, &irb, "reqbufs input");
        printf("input reqbufs count=%u\n", irb.count);
    }
    int type = V4L2_BUF_TYPE_VIDEO_CAPTURE_MPLANE;
    if (xioctl(fd, VIDIOC_STREAMON, &type, "streamon"))
        return 1;

    struct v4l2_plane qp[2];
    struct v4l2_buffer qb = { .type = V4L2_BUF_TYPE_VIDEO_CAPTURE_MPLANE, .index = 0, .memory = V4L2_MEMORY_MMAP, .length = 2, .m.planes = qp };
    memset(qp, 0, sizeof(qp));
    if (xioctl(fd, VIDIOC_QUERYBUF, &qb, "querybuf"))
        return 1;
    size_t pool_len = qp[0].length;
    uint8_t *pool = mmap(NULL, pool_len, PROT_READ, MAP_SHARED, fd, 0);
    printf("pool len %zu mmap %p\n", pool_len, pool);

    uint8_t *stage = malloc(8 << 20);
    double t0 = now(), first = 0, last = 0;
    size_t fed = 0;
    int frames = 0, held = 0;
    int held_idx[64];
    int64_t last_pts = -1;
    int out_of_order = 0;
    int idle = 0;

    while (idle < 300) {
        int progressed = 0;

        if (fed < units) {
            struct v4l2_buffer db = { .type = V4L2_BUF_TYPE_VIDEO_OUTPUT, .memory = V4L2_MEMORY_USERPTR };
            int dq = ioctl(fd, VIDIOC_DQBUF, &db);
            if (fed < 2)
                printf("input dqbuf -> %d errno=%d idx=%u\n", dq, dq ? errno : 0, db.index);
            struct v4l2_buffer ib = { .type = V4L2_BUF_TYPE_VIDEO_OUTPUT, .index = 0, .memory = V4L2_MEMORY_USERPTR };
            memcpy(stage, data + starts[fed], starts[fed + 1] - starts[fed]);
            ib.m.userptr = (unsigned long)stage;
            ib.length = starts[fed + 1] - starts[fed];
            ib.timestamp.tv_sec = (fed * 1000 / 30) / 1000;
            ib.timestamp.tv_usec = ((fed * 1000 / 30) % 1000) * 1000;
            if (ioctl(fd, VIDIOC_QBUF, &ib) == 0) {
                fed++;
                progressed = 1;
            } else if (errno != EAGAIN) {
                printf("qbuf input %zu failed: %d %s\n", fed, errno, strerror(errno));
                break;
            }
        }

        struct v4l2_event ev;
        while (ioctl(fd, VIDIOC_DQEVENT, &ev) == 0) {
            printf("event 0x%x at %.0fms", ev.type, (now() - t0) * 1000);
            dump(" data", ev.u.data, 32);
            if (ev.type == 0x8000001) {
                struct v4l2_format g = { .type = V4L2_BUF_TYPE_VIDEO_CAPTURE_MPLANE };
                if (ioctl(fd, VIDIOC_G_FMT, &g) == 0)
                    printf("capture fmt %ux%u planes=%u bpl0=%u bpl1=%u size0=%u\n", g.fmt.pix_mp.width, g.fmt.pix_mp.height, g.fmt.pix_mp.num_planes,
                           g.fmt.pix_mp.plane_fmt[0].bytesperline, g.fmt.pix_mp.plane_fmt[1].bytesperline, g.fmt.pix_mp.plane_fmt[0].sizeimage);
            }
        }

        struct v4l2_plane op[2];
        struct v4l2_buffer ob = { .type = V4L2_BUF_TYPE_VIDEO_CAPTURE_MPLANE, .memory = V4L2_MEMORY_MMAP, .length = 2, .m.planes = op };
        memset(op, 0, sizeof(op));
        if (ioctl(fd, VIDIOC_DQBUF, &ob) == 0) {
            int64_t pts = (int64_t)ob.timestamp.tv_sec * 1000 + ob.timestamp.tv_usec / 1000;
            frames++;
            progressed = 1;
            last = now() - t0;
            if (frames == 1)
                first = last;
            if (pts < last_pts)
                out_of_order++;
            last_pts = pts;
            if (frames <= 2) {
                uint8_t info[584];
                struct v4l2_ext_control fc = { .id = MFC_EXT_FRAME, .size = sizeof(info), .ptr = info };
                struct v4l2_ext_controls fcs = { .which = 0xa20000, .count = 1, .controls = &fc };
                memset(info, 0, sizeof(info));
                if (ioctl(fd, VIDIOC_G_EXT_CTRLS, &fcs) == 0) {
                    size_t k;
                    printf("frame info hex");
                    for (k = 0; k < sizeof(info) / 4; k++)
                        printf(" %x", ((uint32_t *)info)[k]);
                    printf("\n");
                }
            }
            if (frames <= 3 || frames % 30 == 0) {
                uint32_t sum = 0, nz = 0;
                size_t k;
                if (pool != MAP_FAILED)
                    for (k = 0; k < (size_t)2048 * height * 3 / 2; k += 61) {
                        sum += pool[op[0].data_offset + k];
                        nz += pool[op[0].data_offset + k] != 0;
                    }
                printf("cpu scan nonzero=%u\n", nz);
                printf("frame %d idx=%u pts=%lld flags=0x%x y_off=%u uv_off=%u y-sum=%u at %.0fms\n", frames, ob.index, (long long)pts, ob.flags,
                       op[0].data_offset, op[1].data_offset, sum, last * 1000);
            }
            if (max_frames && held < max_frames && held < 64) {
                held_idx[held++] = ob.index;
            } else {
                struct v4l2_buffer rb2 = { .type = V4L2_BUF_TYPE_VIDEO_CAPTURE_MPLANE, .index = ob.index, .memory = V4L2_MEMORY_MMAP, .length = 0 };
                xioctl(fd, VIDIOC_QBUF, &rb2, "qbuf capture");
            }
        }

        if (!progressed) {
            struct pollfd pfd = { .fd = fd, .events = POLLIN | POLLPRI | POLLOUT };
            poll(&pfd, 1, 10);
            idle++;
        } else {
            idle = 0;
        }
    }

    c.id = MFC_CID_LEVEL;
    ioctl(fd, VIDIOC_G_CTRL, &c);
    printf("RESULT units=%zu fed=%zu frames=%d out_of_order=%d first=%.0fms last=%.0fms fps=%.1f held=%d level=%d\n", units, fed, frames, out_of_order,
           first * 1000, last * 1000, frames > 1 ? (frames - 1) / (last - first) : 0.0, held, c.value);
    for (i = 0; i < (size_t)held; i++) {
        struct v4l2_buffer rb2 = { .type = V4L2_BUF_TYPE_VIDEO_CAPTURE_MPLANE, .index = held_idx[i], .memory = V4L2_MEMORY_MMAP, .length = 0 };
        ioctl(fd, VIDIOC_QBUF, &rb2);
    }
    type = V4L2_BUF_TYPE_VIDEO_CAPTURE_MPLANE;
    ioctl(fd, VIDIOC_STREAMOFF, &type);
    close(pool_fd);
    close(fd);
    return 0;
}
