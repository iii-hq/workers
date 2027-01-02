// The time of day comes from the file `TEST_CLOCK`: milliseconds, as eight bytes.
#define _GNU_SOURCE
#include <dlfcn.h>
#include <fcntl.h>
#include <stdint.h>
#include <stdlib.h>
#include <sys/mman.h>
#include <time.h>

int clock_gettime(clockid_t id, struct timespec *t) {
  static int (*real)(clockid_t, struct timespec *);
  static volatile int64_t *at;
  if (!real) {
    const char *name = getenv("TEST_CLOCK");
    int fd = name ? open(name, O_RDONLY) : -1;
    void *m = fd < 0 ? MAP_FAILED : mmap(0, 8, PROT_READ, MAP_SHARED, fd, 0);
    if (m != MAP_FAILED) at = m;
    real = dlsym(RTLD_NEXT, "clock_gettime");
  }
  if (id != CLOCK_REALTIME || !at) return real(id, t);
  int64_t ms = *at;
  t->tv_sec = ms / 1000;
  t->tv_nsec = ms % 1000 * 1000000;
  return 0;
}
