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
#include <unistd.h>

#define MFC_CID_A 0x991201
#define MFC_CID_B 0x991205
#define MFC_CID_C 0x991202
#define MFC_EXT_RESET 0xa20003
#define MFC_EXT_INIT 0xa20001
#define MFC_EXT_FRAME 0xa20014
#define MFC_EXT_CLASS 0xa20000

struct mfc {
    int fd;
    int pool_fd;
    int fds[32];
    int count;
    uint8_t *stage;
    size_t stage_len;
    char err[256];
};

struct mfc_frame {
    int32_t index;
    int32_t flags;
    int64_t pts_us;
    int32_t y_offset;
    int32_t uv_offset;
    int32_t width;
    int32_t height;
    int32_t y_pitch;
    int32_t uv_pitch;
    int32_t bit_depth;
    int32_t info[24];
};

static int fail(struct mfc *m, const char *what)
{
    snprintf(m->err, sizeof(m->err), "%s: %d %s", what, errno, strerror(errno));
    return -errno;
}

const char *mfc_error(struct mfc *m)
{
    return m->err;
}

int mfc_pool_fd(struct mfc *m)
{
    return m->pool_fd;
}

int mfc_buffer_fd(struct mfc *m, int index)
{
    if (m->count <= 1)
        return m->pool_fd;
    return index >= 0 && index < m->count ? m->fds[index] : -1;
}

int mfc_count(struct mfc *m)
{
    return m->count;
}

struct mfc *mfc_open2(const char *dev, uint32_t fourcc, int width, int height, int count, int mode);

struct mfc *mfc_open(const char *dev, uint32_t fourcc, int width, int height)
{
    return mfc_open2(dev, fourcc, width, height, 1, 6);
}

struct mfc *mfc_open2(const char *dev, uint32_t fourcc, int width, int height, int count, int mode)
{
    static const uint32_t events[] = { 0x8000001, 0x8000003, 0x8000006, 0x8000007, 0x8000008, 0x8000009, 0x800000a, 0x8000016 };
    struct mfc *m = calloc(1, sizeof(*m));
    size_t i;

    m->fd = open(dev, O_RDWR | O_NONBLOCK | O_CLOEXEC);
    m->pool_fd = -1;
    if (m->fd < 0) {
        fail(m, "open");
        return m;
    }
    struct v4l2_requestbuffers rb = { .count = count, .type = V4L2_BUF_TYPE_VIDEO_CAPTURE_MPLANE, .memory = V4L2_MEMORY_MMAP };
    if (ioctl(m->fd, VIDIOC_REQBUFS, &rb)) {
        fail(m, "reqbufs");
        return m;
    }
    m->count = rb.count;
    for (i = 0; i < rb.count && i < 32; i++) {
        struct v4l2_exportbuffer eb = { .type = V4L2_BUF_TYPE_VIDEO_CAPTURE_MPLANE, .index = i, .flags = O_RDWR | O_CLOEXEC };
        if (ioctl(m->fd, VIDIOC_EXPBUF, &eb)) {
            fail(m, "expbuf");
            return m;
        }
        m->fds[i] = eb.fd;
    }
    m->pool_fd = m->fds[0];
    for (i = 0; i < sizeof(events) / sizeof(events[0]); i++) {
        struct v4l2_event_subscription sub = { .type = events[i] };
        ioctl(m->fd, VIDIOC_SUBSCRIBE_EVENT, &sub);
    }
    struct v4l2_format f = { .type = V4L2_BUF_TYPE_VIDEO_OUTPUT };
    f.fmt.pix.pixelformat = fourcc;
    if (ioctl(m->fd, VIDIOC_S_FMT, &f)) {
        fail(m, "s_fmt");
        return m;
    }
    struct v4l2_control c = { .id = MFC_CID_A, .value = mode };
    ioctl(m->fd, VIDIOC_S_CTRL, &c);
    c.id = MFC_CID_B;
    c.value = 128;
    ioctl(m->fd, VIDIOC_S_CTRL, &c);
    uint32_t init[10] = { 0, 0, (uint32_t)width, (uint32_t)height, 0x001e0000, 0x00010000, 1, 0, 0, 0 };
    struct v4l2_ext_control ec[2];
    memset(ec, 0, sizeof(ec));
    ec[0].id = MFC_EXT_RESET;
    ec[1].id = MFC_EXT_INIT;
    ec[1].size = sizeof(init);
    ec[1].ptr = init;
    struct v4l2_ext_controls ecs = { .which = MFC_EXT_CLASS, .count = 2, .controls = ec };
    if (ioctl(m->fd, VIDIOC_S_EXT_CTRLS, &ecs)) {
        fail(m, "init ctrls");
        return m;
    }
    c.id = MFC_CID_C;
    c.value = 0;
    ioctl(m->fd, VIDIOC_S_CTRL, &c);
    int type = V4L2_BUF_TYPE_VIDEO_CAPTURE_MPLANE;
    if (ioctl(m->fd, VIDIOC_STREAMON, &type)) {
        fail(m, "streamon");
        return m;
    }
    m->stage_len = 8 << 20;
    m->stage = malloc(m->stage_len);
    return m;
}

int mfc_ok(struct mfc *m)
{
    return m->fd >= 0 && m->pool_fd >= 0 && m->stage;
}

int mfc_feed(struct mfc *m, const uint8_t *data, int len, int64_t pts_us)
{
    struct v4l2_buffer db = { .type = V4L2_BUF_TYPE_VIDEO_OUTPUT, .memory = V4L2_MEMORY_USERPTR };
    ioctl(m->fd, VIDIOC_DQBUF, &db);
    if ((size_t)len > m->stage_len)
        return -EFBIG;
    memcpy(m->stage, data, len);
    struct v4l2_buffer ib = { .type = V4L2_BUF_TYPE_VIDEO_OUTPUT, .index = 0, .memory = V4L2_MEMORY_USERPTR };
    ib.m.userptr = (unsigned long)m->stage;
    ib.length = len;
    ib.timestamp.tv_sec = pts_us / 1000000;
    ib.timestamp.tv_usec = pts_us % 1000000;
    if (ioctl(m->fd, VIDIOC_QBUF, &ib))
        return errno == EAGAIN ? -EAGAIN : fail(m, "qbuf input");
    return 0;
}

int mfc_receive(struct mfc *m, struct mfc_frame *out, int timeout_ms)
{
    struct v4l2_plane op[2];
    struct v4l2_buffer ob = { .type = V4L2_BUF_TYPE_VIDEO_CAPTURE_MPLANE, .memory = V4L2_MEMORY_MMAP, .length = 2, .m.planes = op };
    struct v4l2_event ev;

    for (;;) {
        while (ioctl(m->fd, VIDIOC_DQEVENT, &ev) == 0) {
        }
        memset(op, 0, sizeof(op));
        if (ioctl(m->fd, VIDIOC_DQBUF, &ob) == 0)
            break;
        if (errno != EAGAIN)
            return fail(m, "dqbuf capture");
        if (timeout_ms <= 0)
            return -EAGAIN;
        struct pollfd pfd = { .fd = m->fd, .events = POLLIN | POLLPRI };
        poll(&pfd, 1, timeout_ms > 20 ? 20 : timeout_ms);
        timeout_ms -= 20;
    }
    memset(out, 0, sizeof(*out));
    out->index = ob.index;
    out->flags = ob.flags;
    out->pts_us = (int64_t)ob.timestamp.tv_sec * 1000000 + ob.timestamp.tv_usec;
    out->y_offset = op[0].data_offset;
    out->uv_offset = op[1].data_offset;
    uint32_t info[146];
    struct v4l2_ext_control fc = { .id = MFC_EXT_FRAME, .size = sizeof(info), .ptr = info };
    struct v4l2_ext_controls fcs = { .which = MFC_EXT_CLASS, .count = 1, .controls = &fc };
    memset(info, 0, sizeof(info));
    if (ioctl(m->fd, VIDIOC_G_EXT_CTRLS, &fcs) == 0) {
        memcpy(out->info, info, sizeof(out->info));
        out->width = info[3];
        out->height = info[4];
        out->bit_depth = info[9];
        out->y_pitch = info[22];
        out->uv_pitch = info[23];
    }
    return 0;
}

int mfc_release(struct mfc *m, int index)
{
    struct v4l2_buffer rb = { .type = V4L2_BUF_TYPE_VIDEO_CAPTURE_MPLANE, .index = index, .memory = V4L2_MEMORY_MMAP };
    if (ioctl(m->fd, VIDIOC_QBUF, &rb))
        return fail(m, "qbuf capture");
    return 0;
}

int mfc_eos(struct mfc *m, int how)
{
    if (how == 0) {
        struct v4l2_buffer db = { .type = V4L2_BUF_TYPE_VIDEO_OUTPUT, .memory = V4L2_MEMORY_USERPTR };
        ioctl(m->fd, VIDIOC_DQBUF, &db);
        struct v4l2_buffer ib = { .type = V4L2_BUF_TYPE_VIDEO_OUTPUT, .index = 0, .memory = V4L2_MEMORY_USERPTR };
        ib.m.userptr = (unsigned long)m->stage;
        ib.length = 0;
        if (ioctl(m->fd, VIDIOC_QBUF, &ib))
            return fail(m, "eos empty qbuf");
        return 0;
    }
    if (how == 1) {
        struct v4l2_decoder_cmd cmd = { .cmd = V4L2_DEC_CMD_STOP };
        if (ioctl(m->fd, VIDIOC_DECODER_CMD, &cmd))
            return fail(m, "decoder_cmd stop");
        return 0;
    }
    if (how == 2) {
        struct v4l2_ext_control ec = { .id = 0xa20017 };
        struct v4l2_ext_controls ecs = { .which = MFC_EXT_CLASS, .count = 1, .controls = &ec };
        if (ioctl(m->fd, VIDIOC_S_EXT_CTRLS, &ecs))
            return fail(m, "ctrl 0xa20017");
        return 0;
    }
    return -EINVAL;
}

void mfc_close(struct mfc *m)
{
    int type = V4L2_BUF_TYPE_VIDEO_CAPTURE_MPLANE;
    if (m->fd >= 0) {
        ioctl(m->fd, VIDIOC_STREAMOFF, &type);
        close(m->fd);
    }
    for (int i = 0; i < m->count && i < 32; i++)
        close(m->fds[i]);
    free(m->stage);
    free(m);
}
