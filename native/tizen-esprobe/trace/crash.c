#define _GNU_SOURCE
#include <dlfcn.h>
#include <pthread.h>
#include <stdlib.h>
#include <time.h>
#include <fcntl.h>
#include <signal.h>
#include <stdio.h>
#include <string.h>
#include <ucontext.h>
#include <sys/syscall.h>
#include <unistd.h>

static char path[512];
static struct sigaction old[65];

static void describe(int fd, const char *what, unsigned long addr)
{
    Dl_info info;
    char line[600];
    int n;
    if (dladdr((void *)addr, &info) && info.dli_fname)
        n = snprintf(line, sizeof(line), "%s 0x%lx %s+0x%lx (%s)\n", what, addr,
                     info.dli_fname, addr - (unsigned long)info.dli_fbase,
                     info.dli_sname ? info.dli_sname : "?");
    else
        n = snprintf(line, sizeof(line), "%s 0x%lx ?\n", what, addr);
    write(fd, line, n);
}

static void handler(int sig, siginfo_t *si, void *ctx)
{
    ucontext_t *uc = ctx;
    int fd = open(path, O_WRONLY | O_CREAT | O_APPEND, 0644);
    if (fd >= 0) {
        char line[200];
        int n = snprintf(line, sizeof(line), "signal %d addr %p tid %ld\n", sig, si->si_addr, (long)syscall(SYS_gettid));
        write(fd, line, n);
        describe(fd, "pc", uc->uc_mcontext.arm_pc);
        describe(fd, "lr", uc->uc_mcontext.arm_lr);
        unsigned long *sp = (unsigned long *)uc->uc_mcontext.arm_sp;
        for (int i = 0; i < 64; i++) {
            Dl_info info;
            if (dladdr((void *)sp[i], &info) && info.dli_fname && strstr(info.dli_fname, ".so"))
                describe(fd, "stack", sp[i]);
        }
        close(fd);
    }
    sigaction(sig, &old[sig], NULL);
}

static void note(const char *what)
{
    int fd = open(path, O_WRONLY | O_CREAT | O_APPEND, 0644);
    if (fd >= 0) {
        write(fd, what, strlen(what));
        close(fd);
    }
}

static void at_exit(void)
{
    note("atexit\n");
}

static void *beat(void *arg)
{
    char file[600];
    snprintf(file, sizeof(file), "%s.beat", path);
    for (;;) {
        struct timespec ts;
        clock_gettime(CLOCK_MONOTONIC, &ts);
        char line[64];
        int n = snprintf(line, sizeof(line), "%ld.%03ld\n", (long)ts.tv_sec, ts.tv_nsec / 1000000);
        int fd = open(file, O_WRONLY | O_CREAT | O_TRUNC, 0644);
        if (fd >= 0) {
            write(fd, line, n);
            close(fd);
        }
        usleep(250000);
    }
    return NULL;
}

void crash_install(const char *file)
{
    snprintf(path, sizeof(path), "%s", file);
    struct sigaction sa;
    memset(&sa, 0, sizeof(sa));
    sa.sa_sigaction = handler;
    sa.sa_flags = SA_SIGINFO | SA_ONSTACK;
    int sigs[] = { SIGSEGV, SIGBUS, SIGILL, SIGABRT, SIGFPE, SIGTERM, SIGTRAP, SIGSYS, SIGQUIT, SIGPIPE };
    for (int i = 0; i < 10; i++)
        sigaction(sigs[i], &sa, &old[sigs[i]]);
    for (int sig = 1; sig < 65; sig++) {
        if (sig == SIGKILL || sig == SIGSTOP || sig == SIGCHLD || sig == SIGCONT || sig == SIGWINCH || sig == SIGURG)
            continue;
        struct sigaction cur;
        if (sigaction(sig, NULL, &cur) == 0 && !(cur.sa_flags & SA_SIGINFO) && cur.sa_handler == SIG_DFL)
            sigaction(sig, &sa, &old[sig]);
    }
    atexit(at_exit);
    pthread_t t;
    pthread_create(&t, NULL, beat, NULL);
}
