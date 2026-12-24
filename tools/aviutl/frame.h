/* Binary layout of the classic 32-bit AviUtl SDK's video callback. */
#include <windows.h>
#include <stddef.h>
#include <stdint.h>

typedef struct { int16_t y, cb, cr; } YC;
typedef struct {
    int flags;
    YC *edit, *temp;
    int w, h, max_w, max_h, frame, count, original_w, original_h;
    short *audio;
    int samples, channels;
    void *pixel, *editor;
    int pixel_bytes, stride, reserved[8];
} Frame;

typedef struct Filter Filter;
struct Filter {
    int flags, x, y;
    char *name;
    int tracks;
    char **track_names;
    int *defaults, *minimum, *maximum;
    int checks;
    char **check_names;
    int *checked;
    BOOL (__cdecl *process)(Filter *, Frame *);
    BOOL (__cdecl *init)(Filter *), (__cdecl *exit)(Filter *);
    void *update, *window_proc;
    int *track, *check;
    void *extra;
    int extra_size;
    char *info;
    void *save_start, *save_end, *services;
    HWND window;
    HINSTANCE instance;
    void *extra_defaults, *save_frame, *project_load, *project_save, *modify_title;
    char *path;
    int reserved[2];
};
_Static_assert(sizeof(YC) == 6 && sizeof(Frame) == 104 && offsetof(Filter, process) == 48 && offsetof(Filter, track) == 68, "use i686 MinGW");
