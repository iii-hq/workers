/* Base-owned prerequisite control for disposable R7 qualification only.
 * No worker input, logs, device access, mounts or payload execution. The
 * only exec targets are fixed root-installed copies of this reference.
 * After unshare, do nothing except map this process's own IDs and exit. */
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <pwd.h>
#include <sched.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/prctl.h>
#include <sys/stat.h>
#include <unistd.h>

#define ADAPTER "/infra/adapter"
#define JAIL "/usr/local/libexec/iii/iii-jail"
#if defined(__x86_64__)
#define PROFILE "r7-adapter"
#define BACKEND_NS CLONE_NEWCGROUP
#elif defined(__aarch64__)
#define PROFILE "r7-iii-jail"
#define BACKEND_NS CLONE_NEWPID
#else
#error unsupported R7 architecture
#endif

static int read_record(const char *path, char *buf, size_t cap) {
    int fd = open(path, O_RDONLY | O_CLOEXEC);
    if (fd < 0) return -1;
    size_t used = 0;
    while (used < cap - 1) {
        ssize_t n = read(fd, buf + used, cap - 1 - used);
        if (n < 0 && errno == EINTR) continue;
        if (n < 0) break;
        if (n == 0) {
            close(fd);
            buf[used] = 0;
            /* Some proc attributes include one terminal NUL. */
            if (used && buf[used-1] == 0) --used;
            return memchr(buf, 0, used) == NULL ? 0 : -1;
        }
        used += (size_t)n;
    }
    close(fd);
    return -1;
}

static int no_caps(const char *key, const char *status) {
    const char *p = strstr(status, key);
    if (!p) return 0;
    p += strlen(key);
    p += strspn(p, " \t");
    size_t len = strspn(p, "0");
    return len > 0 && p[len] == '\n';
}

static int identity_ok(void) {
    char group[256], status[8192];
    struct passwd *pw = getpwnam("r7accept");
    return pw && pw->pw_uid && pw->pw_gid && getuid() == pw->pw_uid && geteuid() == getuid()
        && getgid() == pw->pw_gid && getegid() == getgid() && getgroups(0, NULL) == 0
        && read_record("/proc/self/cgroup", group, sizeof(group)) == 0
        && strcmp(group, "0::/system.slice/r7-accept.service/owner\n") == 0
        && read_record("/proc/self/status", status, sizeof(status)) == 0
        && no_caps("\nCapEff:", status) && no_caps("\nCapPrm:", status)
        && no_caps("\nCapInh:", status) && no_caps("\nCapAmb:", status);
}

/* Interpret only the bounded rendering already read by this reference. The
 * exact comparison is the existing gate; all other matches are diagnostics.
 * The kernel prints :namespace:name components joined by //&, with one mode
 * suffix on the complete label (security/apparmor/label.c:aa_label_snxprint).
 */
static int classify_profile(char *buf, const char *expected) {
    size_t n = strlen(buf);
    if (n && buf[n-1] == '\n') buf[n-1] = 0;
    size_t len = strlen(expected);
    if (strncmp(buf, expected, len) == 0) {
        const char *mode = buf + len;
        if (!*mode || strcmp(mode, " (unconfined)") == 0 || strcmp(mode, " (enforce)") == 0) return 70;
    }
    if (strcmp(buf, "unconfined") == 0) return 120;
    if (strpbrk(buf, "\r\n")) return 80;

    char *suffix = strrchr(buf, ' ');
    if (suffix && suffix[1] == '(') {
        const char *const modes[] = {" (enforce)", " (complain)", " (kill)",
                                     " (unconfined)", " (user)", " (mixed)"};
        size_t i = 0;
        while (i < sizeof(modes)/sizeof(modes[0]) && strcmp(suffix, modes[i])) ++i;
        if (i == sizeof(modes)/sizeof(modes[0])) return 80;
        *suffix = 0;
    }
    int component = 0;
    const int stacked = strstr(buf, "//&") != NULL;
    for (char *part = buf; ; ) {
        char *next = strstr(part, "//&");
        if (next) *next = 0;
        int qualified = (*part == ':');
        if (qualified) {
            char *colon = strchr(part + 1, ':');
            if (!colon || colon == part + 1) return 80;
            part = colon + 1;
        }
        if (!*part) return 80;
        if ((qualified || stacked) && strcmp(part, expected) == 0) component = 1;
        if (!next) break;
        part = next + 3;
    }
    return component ? 110 : 80;
}

static int profile_base(const char *aa, const char *expected) {
    if (strcmp(aa, "inactive") == 0) return 100;
    char buf[512];
    if (read_record("/proc/self/attr/apparmor/current", buf, sizeof(buf)) < 0
        && read_record("/proc/self/attr/current", buf, sizeof(buf)) < 0) return 90;
    return classify_profile(buf, expected);
}

/* All destinations are distinct fixed files installed by the base in /infra.
 * No FD or profile attribute is carried into a later exec. */
static int open_result(const char *path) {
    int fd = open(path, O_WRONLY | O_CLOEXEC | O_NOFOLLOW | O_NONBLOCK);
    if (fd < 0) return -1;
    struct stat st;
    if (fstat(fd, &st) || !S_ISREG(st.st_mode) || st.st_nlink != 1 || st.st_uid != geteuid()
        || (st.st_mode & 07777) != 0200 || st.st_size != 0) {
        close(fd);
        return -1;
    }
    return fd;
}

static void record_label(const char *path, int base) {
    int fd = open_result(path);
    if (fd < 0) return;  /* supplemental observation, never a verdict */
    char record[16];
    int n = snprintf(record, sizeof(record), "R7L1:%d", base);
    if (n > 0 && (size_t)n < sizeof(record)) {
        ssize_t written = write(fd, record, (size_t)n);
        (void)written;  /* only a complete, exact record is decoded by the controller */
    }
    close(fd);
}

/* proc mapping files require the complete record in one write. */
static int put(const char *path, const char *s) {
    int fd = open(path, O_WRONLY | O_CLOEXEC);
    if (fd < 0) return 0;
    size_t len = strlen(s);
    ssize_t n = write(fd, s, len);
    int closed = close(fd);
    return n == (ssize_t)len && closed == 0;
}
static int mapped(const char *path, unsigned long own) {
    unsigned long inside, outside, count;
    char extra, buf[256];
    return read_record(path, buf, sizeof(buf)) == 0
        && sscanf(buf, "%lu %lu %lu %c", &inside, &outside, &count, &extra) == 3
        && inside == 0 && outside == own && count == 1;
}

static int readback(unsigned long uid, unsigned long gid) {
    return geteuid() == 0 && getegid() == 0
        && mapped("/proc/self/uid_map", uid) && mapped("/proc/self/gid_map", gid);
}

/* Production uses only the three fixed operations below; offline tests use
 * stubs and never enter any namespace or write a proc file. */
static int measure(unsigned long uid, unsigned long gid, int (*create)(int),
                   int (*store)(const char *, const char *),
                   int (*verify)(unsigned long, unsigned long)) {
    char umap[64], gmap[64];
    snprintf(umap, sizeof(umap), "0 %lu 1", uid);
    snprintf(gmap, sizeof(gmap), "0 %lu 1", gid);
    if (create(CLONE_NEWUSER | CLONE_NEWNS | CLONE_NEWNET | CLONE_NEWIPC | CLONE_NEWUTS | BACKEND_NS)) return 0;
    if (!store("/proc/self/setgroups", "deny")) return 1;
    if (!store("/proc/self/uid_map", umap)) return 2;
    if (!store("/proc/self/gid_map", gmap)) return 3;
    if (!verify(uid, gid)) return 4;
    return 5;
}

int main(int argc, char **argv) {
    if (argc != 4 || (strcmp(argv[2], "live-folder") && strcmp(argv[2], "exact-files"))
        || (strcmp(argv[3], "active") && strcmp(argv[3], "inactive")) || !identity_ok()) return 51;
    char *const empty[] = {NULL};
    if (strcmp(argv[1], "harness") == 0) {
        char *const next[] = {ADAPTER, "entry", argv[2], argv[3], NULL};
        execve(ADAPTER, next, empty);
        return 52;
    }
    if (strcmp(argv[1], "entry") == 0) {
        record_label("/infra/ns-reference.result.entry", profile_base(argv[3], "r7-adapter"));
        char *const next[] = {ADAPTER, "boot", argv[2], argv[3], NULL};
        execve(ADAPTER, next, empty);
        return 52;
    }
    if (strcmp(argv[1], "boot") == 0) {
        record_label("/infra/ns-reference.result.boot", profile_base(argv[3], "r7-adapter"));
        char *const next[] = {"r7-reference", "check", argv[2], argv[3], NULL};
#if defined(__x86_64__)
        const char *scratch = !strcmp(argv[2], "exact-files") ? "/iii-note-state/reference" : "/run/r7/reference";
        if (mkdir(scratch, 0700) || chdir(scratch)) return 53;
#else
        if (strcmp(argv[2], "live-folder")) return 51;
        int fd = open(JAIL, O_RDONLY | O_NOFOLLOW | O_CLOEXEC);
        struct stat st;
        if (fd < 0 || fstat(fd, &st) || !S_ISREG(st.st_mode) || st.st_uid || (st.st_mode & 07777) != 0555) return 52;
        char path[64];
        snprintf(path, sizeof(path), "/proc/self/fd/%d", fd);
#endif
        if (prctl(PR_SET_NO_NEW_PRIVS, 1L, 0L, 0L, 0L)) return 54;
#if defined(__x86_64__)
        execve("/proc/self/exe", next, empty);
#else
        execve(path, next, empty);
#endif
        return 52;
    }
    if (strcmp(argv[1], "check")) return 51;
    if (prctl(PR_GET_NO_NEW_PRIVS, 0L, 0L, 0L, 0L) != 1) return 54;
    int base = profile_base(argv[3], PROFILE);
    int proof = open_result("/infra/ns-reference.result");
    if (proof < 0) return 55;
    int status = base + measure(getuid(), getgid(), unshare, put, readback);
    /* Match the process result to a record from inside this reference. */
    char record[16];
    int len = snprintf(record, sizeof(record), "R7N1:%d", status);
    if (len < 0 || (size_t)len >= sizeof(record) || write(proof, record, (size_t)len) != len || close(proof)) return 55;
    return status;
}
