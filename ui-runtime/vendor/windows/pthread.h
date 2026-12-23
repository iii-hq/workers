/* native/windows/pthread.h: the POSIX threads Bellard's QuickJS uses (quickjs.c with CONFIG_ATOMICS: the lock of its
 * class ids, and Atomics.wait and Atomics.notify), on Windows's own lock and condition variable.
 *
 * Only a Windows build puts native/windows on the include path, so QuickJS's sources stay as released
 * (third_party/quickjs/VERSION). Nothing else includes it: iiiui.c's watchdog uses Windows's API itself. */
#ifndef IIIUI_WINDOWS_PTHREAD_H
#define IIIUI_WINDOWS_PTHREAD_H

/* quickjs.c includes this after its own TRUE and FALSE (cutils.h), and without winsock's struct timeval, which
 * sys/time.h here defines. */
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>

#include <errno.h>
#include <sys/time.h> /* clock_gettime */
#include <time.h>

typedef SRWLOCK pthread_mutex_t;
typedef CONDITION_VARIABLE pthread_cond_t;
#define PTHREAD_MUTEX_INITIALIZER SRWLOCK_INIT

static inline int pthread_mutex_lock(pthread_mutex_t *m) {
    AcquireSRWLockExclusive(m);
    return 0;
}

static inline int pthread_mutex_unlock(pthread_mutex_t *m) {
    ReleaseSRWLockExclusive(m);
    return 0;
}

/* QuickJS passes no attributes. */
static inline int pthread_cond_init(pthread_cond_t *c, const void *attr) {
    (void)attr;
    InitializeConditionVariable(c);
    return 0;
}

static inline int pthread_cond_destroy(pthread_cond_t *c) {
    (void)c;
    return 0;
}

static inline int pthread_cond_signal(pthread_cond_t *c) {
    WakeConditionVariable(c);
    return 0;
}

static inline int pthread_cond_wait(pthread_cond_t *c, pthread_mutex_t *m) {
    SleepConditionVariableSRW(c, m, INFINITE, 0);
    return 0;
}

/* `abstime` on CLOCK_REALTIME, as POSIX's. Windows waits a number of milliseconds: rounded up, so the wait never ends
 * before it. 0, or ETIMEDOUT once it has passed. */
static inline int pthread_cond_timedwait(pthread_cond_t *c, pthread_mutex_t *m, const struct timespec *abstime) {
    struct timespec now;
    clock_gettime(CLOCK_REALTIME, &now);
    long long ns = (long long)(abstime->tv_sec - now.tv_sec) * 1000000000LL + (abstime->tv_nsec - now.tv_nsec);
    if (ns <= 0) return ETIMEDOUT;
    long long ms = (ns + 999999) / 1000000;
    if (SleepConditionVariableSRW(c, m, ms >= (long long)INFINITE ? INFINITE - 1 : (DWORD)ms, 0)) return 0;
    return GetLastError() == ERROR_TIMEOUT ? ETIMEDOUT : EINVAL;
}

#endif
