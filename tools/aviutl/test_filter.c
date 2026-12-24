#include "frame.h"

/* Invert luminance and swap the host's buffers, exercising both ABI paths. */
static BOOL invert(Filter *filter, Frame *frame) {
    (void)filter;
    for (int i = 0; i < frame->w * frame->h; ++i) {
        frame->temp[i] = frame->edit[i];
        frame->temp[i].y = 4096 - frame->edit[i].y;
    }
    YC *old = frame->edit;
    frame->edit = frame->temp;
    frame->temp = old;
    return TRUE;
}

__declspec(dllexport) Filter *WINAPI GetFilterTable(void) {
    static Filter filter = {.name="SVVM test invert", .process=invert};
    return &filter;
}
