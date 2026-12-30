/* Base-owned control F for disposable platform qualification only. The controller
 * execs it as ptaccept, with no-new-privileges, at a neutral path or bound
 * at a product path. It reads its own label, tries the backend's namespace
 * set, maps its own IDs and exits. No worker input, device use or mounts. */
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

#define NEUTRAL "/infra/ns-reference"
#define RESULT "/infra/control.result"
#define UNIT "0::/system.slice/pt-control.service\n"
/* iii-jail __managed-v1 (jail/mod.rs) and the confined VMM (confined.rs). */
#define JAIL_NS (CLONE_NEWUSER | CLONE_NEWNS | CLONE_NEWNET | CLONE_NEWPID | CLONE_NEWIPC | CLONE_NEWUTS)
#define VMM_NS (CLONE_NEWUSER | CLONE_NEWNS | CLONE_NEWNET | CLONE_NEWIPC | CLONE_NEWUTS | CLONE_NEWCGROUP)
#define CHANGE_REFUSED 56
#define CHANGE_EXEC_REFUSED 57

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

/* systemd User= leaves the primary group as the only supplementary group. */
static int groups_ok(gid_t gid) {
    gid_t list[2];
    int n = getgroups(2, list);
    return n == 0 || (n == 1 && list[0] == gid);
}

static int identity_ok(void) {
    char group[256], status[8192];
    struct passwd *pw = getpwnam("ptaccept");
    return pw && pw->pw_uid && pw->pw_gid && getuid() == pw->pw_uid && geteuid() == getuid()
        && getgid() == pw->pw_gid && getegid() == getgid() && groups_ok(pw->pw_gid)
        && prctl(PR_GET_NO_NEW_PRIVS, 0L, 0L, 0L, 0L) == 1
        && read_record("/proc/self/cgroup", group, sizeof(group)) == 0 && strcmp(group, UNIT) == 0
        && read_record("/proc/self/status", status, sizeof(status)) == 0
        && no_caps("\nCapEff:", status) && no_caps("\nCapPrm:", status)
        && no_caps("\nCapInh:", status) && no_caps("\nCapAmb:", status);
}

/* Only fixed, short profile names reach this fixture. */
static int label_ok(const char *s) {
    size_t n = strlen(s);
    return n > 0 && n <= 32 && strspn(s, "abcdefghijklmnopqrstuvwxyz0123456789-") == n;
}

static int flags_of(const char *name) {
    if (strcmp(name, "jail") == 0) return JAIL_NS;
    if (strcmp(name, "vmm") == 0) return VMM_NS;
    return 0;
}

/* Interpret only the bounded rendering already read by this fixture. The
 * kernel prints :namespace:name components joined by //&, with one mode
 * suffix on the complete label (security/apparmor/label.c:aa_label_snxprint).
 * 70 exact, 80 different, 110 a component, 120 the literal "unconfined". */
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

/* 90: the attribute could not be read. */
static int profile_base(const char *expected) {
    char buf[512];
    if (read_record("/proc/self/attr/apparmor/current", buf, sizeof(buf)) < 0
        && read_record("/proc/self/attr/current", buf, sizeof(buf)) < 0) return 90;
    return classify_profile(buf, expected);
}

/* The controller creates the only destination, empty and write-only. */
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

/* Match the process result to a record from inside this fixture. */
static int finish(int proof, int status) {
    char record[16];
    int len = snprintf(record, sizeof(record), "PTN1:%d", status);
    if (len < 0 || (size_t)len >= sizeof(record) || write(proof, record, (size_t)len) != len || close(proof)) return 55;
    return status;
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
static int measure(unsigned long uid, unsigned long gid, int flags, int (*create)(int),
                   int (*store)(const char *, const char *),
                   int (*verify)(unsigned long, unsigned long)) {
    char umap[64], gmap[64];
    snprintf(umap, sizeof(umap), "0 %lu 1", uid);
    snprintf(gmap, sizeof(gmap), "0 %lu 1", gid);
    if (create(flags)) return 0;
    if (!store("/proc/self/setgroups", "deny")) return 1;
    if (!store("/proc/self/uid_map", umap)) return 2;
    if (!store("/proc/self/gid_map", gmap)) return 3;
    if (!verify(uid, gid)) return 4;
    return 5;
}

/* usage: ns-reference probe|change-onexec jail|vmm <expected profile> */
int main(int argc, char **argv) {
    if (argc != 4 || !flags_of(argv[2]) || !label_ok(argv[3]) || !identity_ok()) return 51;
    if (strcmp(argv[1], "change-onexec") == 0) {
        char change[64];
        snprintf(change, sizeof(change), "exec %s", argv[3]);
        if (!put("/proc/self/attr/apparmor/exec", change) && !put("/proc/self/attr/exec", change)) {
            int proof = open_result(RESULT);
            return proof < 0 ? 55 : finish(proof, CHANGE_REFUSED);
        }
        char *const next[] = {"ns-reference", "probe", argv[2], argv[3], NULL};
        char *const empty[] = {NULL};
        execve(NEUTRAL, next, empty);
        int proof = open_result(RESULT);
        return proof < 0 ? 55 : finish(proof, CHANGE_EXEC_REFUSED);
    }
    if (strcmp(argv[1], "probe")) return 51;
    int base = profile_base(argv[3]);
    /* Open before unshare: the record must not depend on the new namespace. */
    int proof = open_result(RESULT);
    if (proof < 0) return 55;
    return finish(proof, base + measure(getuid(), getgid(), flags_of(argv[2]), unshare, put, readback));
}
