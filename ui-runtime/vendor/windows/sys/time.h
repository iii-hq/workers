/* native/windows/sys/time.h: what Bellard's QuickJS takes from a Unix's <sys/time.h> and <time.h> that Windows's C
 * library lacks: gettimeofday (Date.now, Math.random's seed) and clock_gettime(CLOCK_REALTIME) (Atomics.wait's
 * deadline, through pthread.h here). Both read the C11 timespec_get, Windows's system time in 100 ns.
 *
 * It also includes <malloc.h>, which quickjs.c includes on Linux only, for its alloca and _msize.
 *
 * Only a Windows build puts native/windows on the include path, so QuickJS's sources stay as released
 * (third_party/quickjs/VERSION). quickjs.c and dtoa.c include it before anything else of QuickJS's, so it includes
 * no <windows.h> (whose TRUE and FALSE would break cutils.h's enum). */
#ifndef IIIUI_WINDOWS_SYS_TIME_H
#define IIIUI_WINDOWS_SYS_TIME_H

#include <malloc.h>
#include <time.h>

/* Not winsock's (a 32-bit long of seconds): nothing that includes this file includes winsock. */
struct timeval {
    long long tv_sec;
    long tv_usec;
};

typedef int clockid_t;
#define CLOCK_REALTIME 0

/* CLOCK_REALTIME only: QuickJS asks for no other clock. */
static inline int clock_gettime(clockid_t id, struct timespec *ts) {
    (void)id;
    return timespec_get(ts, TIME_UTC) == TIME_UTC ? 0 : -1;
}

static inline int gettimeofday(struct timeval *tv, void *tz) {
    struct timespec ts;
    (void)tz;
    if (timespec_get(&ts, TIME_UTC) != TIME_UTC) return -1;
    tv->tv_sec = ts.tv_sec;
    tv->tv_usec = ts.tv_nsec / 1000;
    return 0;
}

#endif
