#include <X11/Xlib.h>
#include <stdio.h>
#include <stdlib.h>
#include <unistd.h>

int main(int argc, char **argv)
{
    int w = argc > 1 ? atoi(argv[1]) : 640;
    int h = argc > 2 ? atoi(argv[2]) : 360;
    Display *dpy = XOpenDisplay(NULL);
    if (!dpy) {
        fprintf(stderr, "xwin: cannot open display\n");
        return 1;
    }
    Window win = XCreateSimpleWindow(dpy, DefaultRootWindow(dpy), 0, 0, (unsigned)w, (unsigned)h,
                                     0, 0, 0);
    XMapWindow(dpy, win);
    XFlush(dpy);
    printf("0x%lx\n", (unsigned long)win);
    fflush(stdout);
    for (;;) {
        XEvent ev;
        XNextEvent(dpy, &ev);
    }
}
