/* Shift CLOCK_REALTIME (and time(), gettimeofday()) back by SHIFT_SECONDS for one process tree.
   A diagnostic for A7's rule 1: notes are titled "Note from <local date>", so a run's date enters
   the embedded text of every note. Build: gcc -shared -fPIC -O2 -o /tmp/shift_clock.so eval/research2/a7_shift_clock.c -ldl
   Use: LD_PRELOAD=/tmp/shift_clock.so SHIFT_SECONDS=86400 <command> */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <stdlib.h>
#include <time.h>
#include <sys/time.h>

static long shift(void) {
    const char *s = getenv("SHIFT_SECONDS");
    return s ? atol(s) : 0;
}

int clock_gettime(clockid_t clk, struct timespec *tp) {
    static int (*real)(clockid_t, struct timespec *) = 0;
    if (!real) real = dlsym(RTLD_NEXT, "clock_gettime");
    int r = real(clk, tp);
    if (r == 0 && tp && (clk == CLOCK_REALTIME || clk == CLOCK_REALTIME_COARSE)) tp->tv_sec -= shift();
    return r;
}

int gettimeofday(struct timeval *tv, void *tz) {
    static int (*real)(struct timeval *, void *) = 0;
    if (!real) real = dlsym(RTLD_NEXT, "gettimeofday");
    int r = real(tv, tz);
    if (r == 0 && tv) tv->tv_sec -= shift();
    return r;
}

time_t time(time_t *t) {
    struct timespec ts;
    clock_gettime(CLOCK_REALTIME, &ts);
    if (t) *t = ts.tv_sec;
    return ts.tv_sec;
}
