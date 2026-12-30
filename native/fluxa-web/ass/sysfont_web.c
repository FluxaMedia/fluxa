#include <stdio.h>

#include "sysfont.h"

struct ba_sysfont {
    int provider;
};

static struct ba_sysfont shipped;

struct ba_sysfont *ba_sysfont_open(int provider)
{
    if (provider != ASS_FONTPROVIDER_AUTODETECT)
        return NULL;
    shipped.provider = provider;
    return &shipped;
}

void ba_sysfont_close(struct ba_sysfont *s)
{
    (void) s;
}

const char *ba_sysfont_alias(const char *family)
{
    (void) family;
    return NULL;
}

void ba_sysfont_find(struct ba_sysfont *s, const char *name, ba_found found, void *ctx)
{
    (void) s, (void) name, (void) found, (void) ctx;
}

void ba_sysfont_fallback(struct ba_sysfont *s, const char *family, uint32_t cp,
                         unsigned bold, bool italic, ba_found found, void *ctx)
{
    static const char *const scripts[] = {"manrope", "noto_sans_arabic", "noto_sans_hebrew"};
    (void) s, (void) family, (void) cp, (void) italic;
    for (int i = 0; i < 3; i++) {
        char path[64];
        snprintf(path, sizeof(path), "/fonts/%s_%s.ttf", scripts[i],
                 bold >= 600 ? "bold" : "regular");
        found(ctx, path, 0, NULL);
    }
}
