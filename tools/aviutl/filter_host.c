/* i686 helper for explicitly trusted, self-contained video callbacks only. */
#include "frame.h"
#include <fcntl.h>
#include <io.h>
#include <math.h>
#include <stdio.h>
#include <stdlib.h>

static int fail(const char *message) {
    fprintf(stderr, "AviUtl filter: %s\n", message);
    return 1;
}

static int number(const wchar_t *s, int limit) {
    wchar_t *end;
    long value = wcstol(s, &end, 10);
    return !*end && value > 0 && value <= limit ? (int)value : 0;
}

static unsigned char rgb(double component) {
    return component < 0 ? 0 : component > 255 ? 255 : (unsigned char)(component + 0.5);
}

int wmain(int argc, wchar_t **argv) {
    if (argc != 5) return fail("expected AUF width height frame_count");
    int w = number(argv[2], 16384), h = number(argv[3], 16384), count = number(argv[4], INT_MAX);
    if (!w || !h || !count || w * h > 64000000) return fail("invalid dimensions or frame count");
    size_t pixels = (size_t)w * h;
    wchar_t path[32768];
    if (wcslen(argv[1]) + 3 > sizeof(path) / sizeof(*path)) return fail("path too long");
    wcscpy(path, argv[1][0] == L'/' ? L"Z:" : L"");
    wcscat(path, argv[1]);
    for (wchar_t *p = path; *p; ++p) if (*p == '/') *p = L'\\';
    HMODULE module = LoadLibraryExW(path, NULL, LOAD_WITH_ALTERED_SEARCH_PATH);
    if (!module) return fail("LoadLibrary failed");
    typedef Filter *(WINAPI *GetTable)(void);
    GetTable get = (GetTable)GetProcAddress(module, "GetFilterTable");
    Filter *table = get ? get() : NULL;
    if (!table || !table->process) return fail("missing GetFilterTable or func_proc");
    // No audio, display, interlace, extended data, GUI, project or save callbacks.
    if ((table->flags & 0x7c208400) || table->window_proc || table->save_start || table->save_end ||
        table->save_frame || table->project_load || table->project_save || table->update || table->extra_size)
        return fail("requires unsupported AviUtl host services");
    Filter f = *table;
    int tracks[256], checks[256];
    if ((unsigned)f.tracks > 256 || (unsigned)f.checks > 256 || (f.tracks && !f.defaults) || (f.checks && !f.checked))
        return fail("invalid controls");
    if (f.tracks) memcpy(tracks, f.defaults, f.tracks * sizeof(int));
    if (f.checks) memcpy(checks, f.checked, f.checks * sizeof(int));
    f.track = tracks; f.check = checks; f.instance = module;
    YC *image = malloc(pixels * sizeof(YC)), *temp = malloc(pixels * sizeof(YC));
    unsigned char *bytes = malloc(pixels * 3);
    if (!image || !temp || !bytes) return fail("out of memory");
    _setmode(_fileno(stdin), _O_BINARY);
    _setmode(_fileno(stdout), _O_BINARY);
    if (f.init && !f.init(&f)) return fail("initialization failed");
    for (int n = 0; n < count; n++) {
        if (fread(bytes, 3, pixels, stdin) != pixels) return fail("short input");
        for (size_t i = 0; i < pixels; i++) {
            double r = bytes[i*3], g = bytes[i*3+1], b = bytes[i*3+2];
            double y = 0.299*r + 0.587*g + 0.114*b;
            image[i] = (YC){lround(y*4096/255), lround((b-y)*4096/(255*1.772)), lround((r-y)*4096/(255*1.402))};
        }
        Frame frame = {.edit=image, .temp=temp, .w=w, .h=h, .max_w=w, .max_h=h, .frame=n, .count=count,
            .original_w=w, .original_h=h, .pixel_bytes=sizeof(YC), .stride=w*sizeof(YC)};
        if (!f.process(&f, &frame)) return fail("func_proc failed");
        if (frame.w != w || frame.h != h || (frame.edit != image && frame.edit != temp)) return fail("unsupported frame resize or buffer");
        for (size_t i = 0; i < pixels; i++) {
            YC c = frame.edit[i];
            bytes[i*3] = rgb((c.y + 1.402*c.cr)*255/4096);
            bytes[i*3+1] = rgb((c.y - 0.344136*c.cb - 0.714136*c.cr)*255/4096);
            bytes[i*3+2] = rgb((c.y + 1.772*c.cb)*255/4096);
        }
        if (fwrite(bytes, 3, pixels, stdout) != pixels) return fail("short output");
    }
    if (fgetc(stdin) != EOF || ferror(stdin) || fflush(stdout)) return fail("frame stream mismatch");
    if (f.exit && !f.exit(&f)) return fail("shutdown failed");
    FreeLibrary(module);
    return 0;
}
