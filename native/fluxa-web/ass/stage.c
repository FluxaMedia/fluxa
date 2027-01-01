#include <emscripten.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#include "ass/ass.h"

#define CACHE_MB 64

struct picture {
    int x, y, w, h;
    uint8_t *pixels;
};

static ASS_Library *library;
static ASS_Renderer *renderer;
static ASS_Track *track;
static struct picture picture;
static size_t room;
static int width, height;

static int scale(int value, int by)
{
    int t = value * by + 128;
    return (t + (t >> 8)) >> 8;
}

static void stamp(const ASS_Image *img)
{
    int alpha = 255 - (img->color & 255);
    int rgb[3] = {img->color >> 24, img->color >> 16 & 255, img->color >> 8 & 255};
    for (int y = 0; y < img->h; y++) {
        const uint8_t *mask = img->bitmap + (size_t) y * img->stride;
        uint8_t *px = picture.pixels +
            ((size_t) (img->dst_y - picture.y + y) * picture.w + img->dst_x - picture.x) * 4;
        for (int x = 0; x < img->w; x++, px += 4) {
            if (!mask[x])
                continue;
            int cover = scale(mask[x], alpha);
            for (int c = 0; c < 3; c++)
                px[c] = scale(rgb[c], cover) + scale(px[c], 255 - cover);
            px[3] = cover + scale(px[3], 255 - cover);
        }
    }
}

static void straighten(void)
{
    uint8_t *px = picture.pixels, *end = px + (size_t) picture.w * picture.h * 4;
    for (; px < end; px += 4) {
        int alpha = px[3];
        if (!alpha || alpha == 255)
            continue;
        for (int c = 0; c < 3; c++) {
            int value = (px[c] * 255 + alpha / 2) / alpha;
            px[c] = value > 255 ? 255 : value;
        }
    }
}

EMSCRIPTEN_KEEPALIVE int stage_open(void)
{
    library = ass_library_init();
    renderer = library ? ass_renderer_init(library) : NULL;
    if (!renderer)
        return 0;
    ass_set_extract_fonts(library, 1);
    ass_set_cache_limits(renderer, 0, CACHE_MB);
    ass_set_fonts(renderer, NULL, NULL, ASS_FONTPROVIDER_AUTODETECT, NULL, 1);
    return 1;
}

EMSCRIPTEN_KEEPALIVE int stage_load(char *script, int size)
{
    if (track)
        ass_free_track(track);
    ass_clear_fonts(library);
    track = ass_read_memory(library, script, size, NULL);
    ass_set_fonts(renderer, NULL, NULL, ASS_FONTPROVIDER_AUTODETECT, NULL, 1);
    return track != NULL;
}

EMSCRIPTEN_KEEPALIVE int stage_stream(char *header, int size)
{
    if (track)
        ass_free_track(track);
    ass_clear_fonts(library);
    track = ass_new_track(library);
    if (track)
        ass_process_codec_private(track, header, size);
    ass_set_fonts(renderer, NULL, NULL, ASS_FONTPROVIDER_AUTODETECT, NULL, 1);
    return track != NULL;
}

EMSCRIPTEN_KEEPALIVE void stage_event(char *line, int size, double start, double duration)
{
    if (track)
        ass_process_chunk(track, line, size, (long long) start, (long long) duration);
}

EMSCRIPTEN_KEEPALIVE void stage_font(char *name, char *data, int size)
{
    ass_add_font(library, name, data, size);
}

EMSCRIPTEN_KEEPALIVE void stage_fonts(void)
{
    ass_set_fonts(renderer, NULL, NULL, ASS_FONTPROVIDER_AUTODETECT, NULL, 1);
}

EMSCRIPTEN_KEEPALIVE void stage_resize(int w, int h, int video_w, int video_h, int top,
                                       int bottom, int left, int right)
{
    width = w;
    height = h;
    ass_set_frame_size(renderer, w, h);
    ass_set_storage_size(renderer, video_w, video_h);
    ass_set_margins(renderer, top, bottom, left, right);
    ass_set_use_margins(renderer, top < 0 || left < 0);
}

EMSCRIPTEN_KEEPALIVE struct picture *stage_draw(double milliseconds, int again)
{
    int changed = 0;
    if (!track || !width || !height)
        return NULL;
    ASS_Image *images = ass_render_frame(renderer, track, milliseconds, &changed);
    if (!changed && !again)
        return NULL;

    int x0 = width, y0 = height, x1 = 0, y1 = 0;
    for (ASS_Image *img = images; img; img = img->next) {
        if (!img->w || !img->h)
            continue;
        x0 = img->dst_x < x0 ? img->dst_x : x0;
        y0 = img->dst_y < y0 ? img->dst_y : y0;
        x1 = img->dst_x + img->w > x1 ? img->dst_x + img->w : x1;
        y1 = img->dst_y + img->h > y1 ? img->dst_y + img->h : y1;
    }
    picture.x = x0;
    picture.y = y0;
    picture.w = x1 > x0 ? x1 - x0 : 0;
    picture.h = y1 > y0 ? y1 - y0 : 0;
    size_t size = (size_t) picture.w * picture.h * 4;
    if (size > room) {
        free(picture.pixels);
        picture.pixels = malloc(size);
        room = picture.pixels ? size : 0;
    }
    if (!size || !picture.pixels) {
        picture.w = picture.h = 0;
        return &picture;
    }
    memset(picture.pixels, 0, size);
    for (ASS_Image *img = images; img; img = img->next)
        stamp(img);
    straighten();
    return &picture;
}
