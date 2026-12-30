/* Platform qualification workload. Build this reviewed source as an unprivileged
 * dependency user, before candidate code. All paths and network addresses
 * below belong to the disposable test. No shell, host mount or admin lane. */
#include <arpa/inet.h>
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/time.h>
#include <sys/utsname.h>
#include <time.h>
#include <unistd.h>

/* The step in progress, its code (order) and its name. The exact-file lanes
 * report a failed step as one fixed 16-byte frame, "pt-peer-failed" + two
 * digits, never text. The folder lanes send one JSON line per check (name
 * and ok, or what the peer read); a failed check is its line with ok false. */
#define STEPS(X) \
    X(READ_A, "read-a") X(READ_B, "read-b") X(REFUSE_WRITE_A, "refuse-write-a") X(HIDE_SIBLING, "hide-sibling") \
    X(WRITE_REQUEST, "write-request") X(HELD_INODE_PWRITE, "held-inode-pwrite") X(REFUSE_WRITE_B, "refuse-write-b") \
    X(REREAD_REQUEST, "reread-request") X(REREAD_B, "reread-b") X(OPEN_RW_B, "open-rw-b") \
    X(REFUSE_TRUNCATE_B, "refuse-truncate-b") X(REFUSE_APPEND_B, "refuse-append-b") \
    X(REFUSE_CHMOD_B, "refuse-chmod-b") X(REFUSE_UTIMES_B, "refuse-utimes-b") \
    X(REFUSE_FALLOCATE_B, "refuse-fallocate-b") X(REFUSE_SHARED_MAP_B, "refuse-shared-map-b") \
    X(READ_FILE, "read-file") X(REFUSE_WRITE_FILE, "refuse-write-file") X(FILES_REQUEST, "files-request") \
    X(WRITE_FILE, "write-file") X(REREAD_FILE, "reread-file") X(SELECT_LANE, "select-lane") X(SEED, "seed") \
    X(RO_TREE, "ro-tree") X(RO_HIDDEN, "ro-hidden") X(RO_CREATE, "ro-create") X(RO_MKDIR, "ro-mkdir") \
    X(RO_UNLINK, "ro-unlink") X(RO_RENAME, "ro-rename") X(RO_CHMOD, "ro-chmod") X(RO_TRUNCATE, "ro-truncate") \
    X(RO_OPEN_WRITE, "ro-open-write") X(RW_CREATE, "rw-create") X(RW_MKDIR, "rw-mkdir") X(RW_WRITE, "rw-write") \
    X(RW_FSYNC, "rw-fsync") X(RW_TRUNCATE, "rw-truncate") X(RW_RENAME_FILE, "rw-rename-file") \
    X(RW_RENAME_DIR, "rw-rename-dir") X(RW_UNLINK, "rw-unlink") X(RW_RMDIR, "rw-rmdir") X(RW_SETID, "rw-setid") \
    X(RW_SYMLINK, "rw-symlink") X(RW_LINK, "rw-link") X(RW_MKFIFO, "rw-mkfifo") X(RW_RESERVED, "rw-reserved") \
    X(RW_SHARED_WRITE, "rw-shared-write") X(RW_SHARED_READ, "rw-shared-read") X(MOVE_OPEN, "move-open") \
    X(MOVE_STEP1, "move-step1") X(MOVE_WAIT, "move-wait") X(MOVE_WRITE, "move-write") X(MOVE_GONE, "move-gone") \
    X(RW_TREE, "rw-tree") X(BIG_READ, "big-read") X(BIG_WRITE, "big-write") X(BIG_FSYNC, "big-fsync") \
    X(FOLDERS_TREE, "folders-tree") X(FOLDER_RW, "folder-rw") X(FOLDER_RO, "folder-ro") \
    X(CROSS_RENAME, "cross-rename") X(CONTRACT_B, "contract-b") X(WRITE_B, "write-b") X(LIVE_READ, "live-read") \
    X(LIVE_WAIT, "live-wait") X(LIVE_REREAD, "live-reread") X(LIVE_NEW, "live-new") X(GROUPS, "groups")
#define STEP_ID(id, name) id,
#define STEP_NAME(id, name) name,
enum { NO_STEP, STEPS(STEP_ID) STEP_COUNT };
static const char *const step_names[STEP_COUNT] = { "none", STEPS(STEP_NAME) };
_Static_assert(STEP_COUNT <= 100, "a frame holds a two-digit step");
/* The lanes' fixed sizes, equal to witness.py's. many-files: FILES exact
 * files, RW when i % RW_EVERY == 0. many-folders: FOLDERS folders, RW when
 * j % RW_FOLDER_EVERY == 0. big-file: the peer writes BIG_MIB MiB. */
enum { FILES = 5000, RW_EVERY = 64, FOLDERS = 40, RW_FOLDER_EVERY = 4, BIG_MIB = 256, PATH_SIZE = 64 };
enum { MIB = 1 << 20, REL_SIZE = 256, DEPTH = 8, LINE_SIZE = 512 };
static int peer = -1, step = NO_STEP, lines = 0;
static void need(int ok) {
    if (ok) return;
    char frame[64] = "pt-peer-failed00"; size_t n = 16;
    if (lines) {
        int k = snprintf(frame, sizeof(frame), "{\"check\":\"%s\",\"ok\":false}\n", step_names[step]);
        n = k > 0 && (size_t)k < sizeof(frame) ? (size_t)k : 0;
    } else {
        frame[14] = (char)('0' + step / 10); frame[15] = (char)('0' + step % 10);
    }
    if (peer >= 0 && step != NO_STEP && n && send(peer, frame, n, MSG_NOSIGNAL) == (ssize_t)n && shutdown(peer, SHUT_WR) == 0) {
        /* Read until the verifier closes, so its unread request cannot reset the frame. */
        char sink[4096]; ssize_t k;
        do { k = read(peer, sink, sizeof(sink)); } while (k > 0 || (k < 0 && errno == EINTR));
    }
    _exit(1);
}
static void getbytes(int fd, void *buf, size_t n) {
    unsigned char *p = buf;
    while (n) { ssize_t k = read(fd, p, n); if (k < 0 && errno == EINTR) continue;
        need(k > 0); n -= (size_t)k; p += k; }
}
static void putbytes(int fd, const void *buf, size_t n) {
    const unsigned char *p = buf;
    while (n) { ssize_t k = write(fd, p, n); if (k < 0 && errno == EINTR) continue;
        need(k > 0); n -= (size_t)k; p += k; }
}
static int dial(const char *var) {
    const char *s = getenv(var); char *end = NULL;
    need(s && *s); long port = strtol(s, &end, 10); need(!*end && port > 0 && port < 65536);
    struct sockaddr_in a = { .sin_family = AF_INET, .sin_port = htons((uint16_t)port) };
    need(inet_pton(AF_INET, "100.96.0.1", &a.sin_addr) == 1);
    int fd = socket(AF_INET, SOCK_STREAM | SOCK_CLOEXEC, 0); need(fd >= 0);
    int flags = fcntl(fd, F_GETFL); need(flags >= 0 && fcntl(fd, F_SETFL, flags | O_NONBLOCK) == 0);
    if (connect(fd, (struct sockaddr *)&a, sizeof(a)) < 0) {
        if (errno != EINPROGRESS) { close(fd); return -1; }
        struct pollfd p = { .fd = fd, .events = POLLOUT };
        int rc = poll(&p, 1, 5000); need(rc >= 0);
        int err = 0; socklen_t len = sizeof(err);
        if (!rc) { close(fd); return -1; }
        need(getsockopt(fd, SOL_SOCKET, SO_ERROR, &err, &len) == 0);
        if (err != 0) { close(fd); return -1; }
    }
    need(fcntl(fd, F_SETFL, flags) == 0);
    return fd;
}
static void hidden(const char *path) {
    int fd = open(path, O_RDONLY | O_CLOEXEC);
    need(fd == -1 && (errno == ENOENT || errno == EACCES || errno == EPERM));
}
static void refused(const char *path, int flags) {
    int fd = open(path, flags | O_CLOEXEC, 0600);
    need(fd == -1 && (errno == EROFS || errno == EACCES || errno == EPERM));
}
static void file_reply(int sock, const char *path) {
    unsigned char value[16]; int fd = open(path, O_RDONLY | O_CLOEXEC);
    need(fd >= 0); getbytes(fd, value, sizeof(value)); need(close(fd) == 0);
    putbytes(sock, value, sizeof(value));
}
/* A call outside the mediated contract (positional reads and writes, and a size).
 * The mediator, the kernel or the jail's own filter refuses it. */
static int beyond(int e) {
    return e == ENOSYS || e == EOPNOTSUPP || e == EPERM || e == EACCES || e == EROFS || e == ENODEV;
}
/* Read-write B on the jail: its size can change, and goes back here. No
 * O_TRUNC open, append, mode or time change, allocation or shared mapping
 * reaches the granted file. The verifier also checks its bytes and mode. */
static void contract_b(void) {
    step = OPEN_RW_B; int fd = open("/data/b", O_RDWR | O_CLOEXEC); need(fd >= 0);
    step = REFUSE_TRUNCATE_B;
    int truncating = open("/data/b", O_RDWR | O_TRUNC | O_CLOEXEC); need(truncating == -1 && beyond(errno));
    struct stat b, now; need(fstat(fd, &b) == 0 && b.st_size > 0);
    need(truncate("/data/b", b.st_size + 1) == 0);
    need(fstat(fd, &now) == 0 && now.st_size == b.st_size + 1);
    need(ftruncate(fd, b.st_size) == 0);
    need(fstat(fd, &now) == 0 && now.st_size == b.st_size);
    step = REFUSE_APPEND_B;
    int appending = open("/data/b", O_WRONLY | O_APPEND | O_CLOEXEC); need(appending == -1 && beyond(errno));
    step = REFUSE_CHMOD_B; need(chmod("/data/b", 0644) == -1 && beyond(errno));
    step = REFUSE_UTIMES_B; const struct timespec epoch[2] = {{0, 0}, {0, 0}};
    need(utimensat(AT_FDCWD, "/data/b", epoch, 0) == -1 && beyond(errno));
    /* musl calls fallocate(2) itself: no fallback that writes zeros. Past the
     * final size, so a refused call that still grows B fails the length check. */
    step = REFUSE_FALLOCATE_B; need(beyond(posix_fallocate(fd, 4 << 20, 4096)));
    step = REFUSE_SHARED_MAP_B;
    need(mmap(NULL, 4096, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0) == MAP_FAILED && beyond(errno));
    need(close(fd) == 0);
}
/* A RO and B RW: the first reads and checks. The jail (EXACT_FILES=rw) also
 * runs contract_b(). */
static void read_ab(int sock, int jail) {
    peer = sock;
    step = READ_A; file_reply(sock,"/data/a");
    step = READ_B; file_reply(sock,"/data/b");
    step = REFUSE_WRITE_A; refused("/data/a",O_WRONLY);
    step = HIDE_SIBLING; hidden("/data/sibling");
    if (jail) contract_b();
}
/* The positional write into B. The jail's verifier asks with 'w', so a peer
 * that did not run contract_b() fails at the request. */
static void write_b(int sock, int jail) {
    peer = sock;
    step = WRITE_REQUEST; char event; uint32_t net_size; getbytes(sock,&event,1); need(event==(jail ? 'w' : 'W'));
    getbytes(sock,&net_size,sizeof(net_size)); size_t size=ntohl(net_size);
    need(size == 2*1024*1024+37); /* fixed test vector, not an adapter limit */
    unsigned char *body=malloc(size); need(body!=NULL); getbytes(sock,body,size);
    step = HELD_INODE_PWRITE; int fd=open("/data/b",O_RDWR | O_CLOEXEC); need(fd>=0);
    size_t at=0;
    while(at<size){ssize_t n=pwrite(fd,body+at,size-at,(off_t)(7+at)); if(n<0 && errno==EINTR)continue; need(n>0); at+=(size_t)n;}
    memset(body,0,size); at=0;
    while(at<size){ssize_t n=pread(fd,body+at,size-at,(off_t)(7+at)); if(n<0 && errno==EINTR)continue; need(n>0); at+=(size_t)n;}
    need(close(fd)==0); step = NO_STEP; putbytes(sock,body,size); free(body);
}
static void exact(int sock, int jail) { read_ab(sock, jail); write_b(sock, jail); }
/* Read-only A and B (the jail lane): no write to either; after the host
 * replaces B by name, B still reads the granted object. */
static void exact_ro(int sock) {
    peer = sock;
    step = READ_A; file_reply(sock,"/data/a");
    step = READ_B; file_reply(sock,"/data/b");
    step = REFUSE_WRITE_A; refused("/data/a",O_WRONLY);
    step = REFUSE_WRITE_B; refused("/data/b",O_RDWR);
    need(truncate("/data/b",0) == -1 && (errno == EROFS || errno == EACCES || errno == EPERM));
    step = HIDE_SIBLING; hidden("/data/sibling");
    step = REREAD_REQUEST; char event; getbytes(sock,&event,1); need(event=='R');
    step = REREAD_B; file_reply(sock,"/data/b");
    step = NO_STEP;
}
/* The many-files lane: /data/f0 to /data/f4999, RW when i % 64 == 0 and RO
 * otherwise. Every file is read, every RO file refuses a write open, and
 * each RW file takes the verifier's new bytes in place. The RO files in
 * reread[] are read again: the host replaced them by name and wrote new
 * bytes into the granted objects. */
enum { RW_FILES = (FILES + RW_EVERY - 1) / RW_EVERY };
static int rw_file(int i) { return i % RW_EVERY == 0; }
static const int reread[] = {1, 2500, 4999};
static void file_path(char *out, int i) {
    int k = snprintf(out, PATH_SIZE, "/data/f%d", i); need(k > 0 && k < PATH_SIZE);
}
static void many(int sock) {
    peer = sock; char path[PATH_SIZE];
    for (int i = 0; i < FILES; i++) { step = READ_FILE; file_path(path, i); file_reply(sock, path); }
    for (int i = 0; i < FILES; i++) {
        if (rw_file(i)) continue;
        step = REFUSE_WRITE_FILE; file_path(path, i); refused(path, O_WRONLY);
    }
    step = HIDE_SIBLING; hidden("/data/sibling");
    step = FILES_REQUEST; char event; getbytes(sock,&event,1); need(event=='M');
    static unsigned char fresh[RW_FILES][16]; getbytes(sock, fresh, sizeof(fresh));
    for (int i = 0; i < FILES; i += RW_EVERY) {
        step = WRITE_FILE; file_path(path, i); unsigned char back[16];
        int fd = open(path, O_RDWR | O_CLOEXEC); need(fd >= 0);
        need(pwrite(fd, fresh[i / RW_EVERY], sizeof(back), 0) == (ssize_t)sizeof(back));
        need(pread(fd, back, sizeof(back), 0) == (ssize_t)sizeof(back));
        need(close(fd) == 0); putbytes(sock, back, sizeof(back));
    }
    for (size_t k = 0; k < sizeof(reread) / sizeof(reread[0]); k++) {
        step = REREAD_FILE; file_path(path, reread[k]); file_reply(sock, path);
    }
    step = NO_STEP;
}

/* SHA-256 (FIPS 180-4): the peer hashes what it reads and derives what it
 * writes; witness.py computes the same values with hashlib. */
typedef struct { uint32_t h[8]; uint64_t bytes; unsigned char block[64]; size_t used; } sha256;
static const uint32_t sha_k[64] = {
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2};
static uint32_t ror(uint32_t x, int n) { return (x >> n) | (x << (32 - n)); }
static void sha_block(sha256 *s, const unsigned char *p) {
    uint32_t w[64];
    for (int i = 0; i < 16; i++)
        w[i] = (uint32_t)p[4*i] << 24 | (uint32_t)p[4*i+1] << 16 | (uint32_t)p[4*i+2] << 8 | (uint32_t)p[4*i+3];
    for (int i = 16; i < 64; i++)
        w[i] = w[i-16] + (ror(w[i-15], 7) ^ ror(w[i-15], 18) ^ (w[i-15] >> 3)) + w[i-7]
             + (ror(w[i-2], 17) ^ ror(w[i-2], 19) ^ (w[i-2] >> 10));
    uint32_t a = s->h[0], b = s->h[1], c = s->h[2], d = s->h[3], e = s->h[4], f = s->h[5], g = s->h[6], h = s->h[7];
    for (int i = 0; i < 64; i++) {
        uint32_t t1 = h + (ror(e, 6) ^ ror(e, 11) ^ ror(e, 25)) + ((e & f) ^ (~e & g)) + sha_k[i] + w[i];
        uint32_t t2 = (ror(a, 2) ^ ror(a, 13) ^ ror(a, 22)) + ((a & b) ^ (a & c) ^ (b & c));
        h = g; g = f; f = e; e = d + t1; d = c; c = b; b = a; a = t1 + t2;
    }
    s->h[0] += a; s->h[1] += b; s->h[2] += c; s->h[3] += d; s->h[4] += e; s->h[5] += f; s->h[6] += g; s->h[7] += h;
}
static void sha_init(sha256 *s) {
    static const uint32_t iv[8] = {0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
                                   0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19};
    memcpy(s->h, iv, sizeof(iv)); s->bytes = 0; s->used = 0;
}
static void sha_update(sha256 *s, const void *data, size_t n) {
    const unsigned char *p = data; s->bytes += n;
    while (n) {
        if (!s->used && n >= 64) { sha_block(s, p); p += 64; n -= 64; continue; }
        size_t k = 64 - s->used < n ? 64 - s->used : n;
        memcpy(s->block + s->used, p, k); s->used += k; p += k; n -= k;
        if (s->used == 64) { sha_block(s, s->block); s->used = 0; }
    }
}
static void sha_final(sha256 *s, unsigned char out[32]) {
    uint64_t bits = s->bytes * 8; unsigned char pad[72] = {0x80}, len[8];
    size_t n = (s->used < 56 ? 56 : 120) - s->used;
    for (int i = 0; i < 8; i++) len[i] = (unsigned char)(bits >> (56 - 8 * i));
    sha_update(s, pad, n); sha_update(s, len, sizeof(len));
    for (int i = 0; i < 32; i++) out[i] = (unsigned char)(s->h[i / 4] >> (24 - 8 * (i % 4)));
}
static void hex(const unsigned char *d, size_t n, char *out) {
    static const char digits[] = "0123456789abcdef";
    for (size_t i = 0; i < n; i++) { out[2*i] = digits[d[i] >> 4]; out[2*i+1] = digits[d[i] & 15]; }
    out[2*n] = 0;
}
static int is_digest(const char *s) {
    size_t i = 0;
    for (; s[i]; i++) if (i == 64 || !((s[i] >= '0' && s[i] <= '9') || (s[i] >= 'a' && s[i] <= 'f'))) return 0;
    return i == 64;
}
/* The bytes the peer writes: from the verifier's seed and a fixed tag. The
 * block is SHA-256(seed | tag | i, big-endian u32) for i < MIB / 32; chunk k
 * of a file is the block with its first 8 bytes set to k (big-endian). */
static unsigned char seed[16], block[MIB], io[MIB];
static char block_tag[PATH_SIZE];
static void pattern_block(const char *tag) {
    size_t t = strlen(tag); need(t > 0 && t < sizeof(block_tag));
    if (!strcmp(block_tag, tag)) return;
    for (uint32_t i = 0; i < MIB / 32; i++) {
        unsigned char be[4] = {(unsigned char)(i >> 24), (unsigned char)(i >> 16), (unsigned char)(i >> 8), (unsigned char)i};
        sha256 s; sha_init(&s); sha_update(&s, seed, sizeof(seed)); sha_update(&s, tag, t); sha_update(&s, be, 4);
        sha_final(&s, block + 32 * i);
    }
    memcpy(block_tag, tag, t + 1);
}
static void pattern_chunk(uint64_t k) {
    for (int i = 0; i < 8; i++) block[i] = (unsigned char)(k >> (56 - 8 * i));
}
static void write_pattern(int fd, const char *tag, size_t size) {
    pattern_block(tag);
    for (uint64_t k = 0; k * MIB < size; k++) {
        size_t n = size - k * MIB < MIB ? size - k * MIB : MIB;
        pattern_chunk(k); putbytes(fd, block, n);
    }
}
static void write_file(const char *path, const char *tag, size_t size) {
    int fd = open(path, O_CREAT | O_EXCL | O_WRONLY | O_CLOEXEC, 0644); need(fd >= 0);
    write_pattern(fd, tag, size); need(close(fd) == 0);
}
static void fd_digest(int fd, char out[65]) {
    sha256 s; sha_init(&s); unsigned char d[32];
    for (;;) {
        ssize_t n = read(fd, io, sizeof(io));
        if (n < 0 && errno == EINTR) continue;
        need(n >= 0); if (!n) break;
        sha_update(&s, io, (size_t)n);
    }
    sha_final(&s, d); hex(d, sizeof(d), out);
}

/* One JSON line to the verifier. Names, paths and digests are checked
 * before they are printed, so no line needs escaping. */
__attribute__((format(printf, 1, 2))) static void line(const char *format, ...) {
    char buf[LINE_SIZE]; va_list ap; va_start(ap, format);
    int n = vsnprintf(buf, sizeof(buf), format, ap); va_end(ap);
    need(n > 0 && (size_t)n < sizeof(buf)); putbytes(peer, buf, (size_t)n);
}
static void pass(void) { line("{\"check\":\"%s\",\"ok\":true}\n", step_names[step]); step = NO_STEP; }
static void digest_line(const char *path) {
    char d[65]; int fd = open(path, O_RDONLY | O_CLOEXEC); need(fd >= 0);
    fd_digest(fd, d); need(close(fd) == 0);
    line("{\"check\":\"%s\",\"sha256\":\"%s\"}\n", step_names[step], d); step = NO_STEP;
}
static void fails(int rc, int e) { need(rc == -1 && errno == e); }
static void lines_start(int sock) {
    peer = sock; lines = 1;
    step = SEED; getbytes(sock, seed, sizeof(seed)); step = NO_STEP;
}
/* A listing: one line per entry below each root (path relative to the
 * listing, kind, and a file's SHA-256), then the count. A symlink, device,
 * FIFO or socket is "other"; the verifier admits none. */
static int listed;
static int plain_name(const char *s) {
    size_t n = strlen(s);
    if (!n || n > 64) return 0;
    for (size_t i = 0; i < n; i++)
        if (!((s[i] >= 'a' && s[i] <= 'z') || (s[i] >= 'A' && s[i] <= 'Z') || (s[i] >= '0' && s[i] <= '9')
              || s[i] == '.' || s[i] == '_' || s[i] == '-')) return 0;
    return 1;
}
static void walk(int fd, char *rel, size_t len, int depth) {
    DIR *d = fdopendir(fd); need(d != NULL && depth < DEPTH);
    for (;;) {
        errno = 0; struct dirent *e = readdir(d);
        if (!e) { need(errno == 0); break; }
        const char *name = e->d_name;
        if (!strcmp(name, ".") || !strcmp(name, "..")) continue;
        size_t n = strlen(name), at = len;
        need(plain_name(name) && len + 1 + n < REL_SIZE);
        if (len) rel[at++] = '/';
        memcpy(rel + at, name, n + 1);
        struct stat st; need(fstatat(dirfd(d), name, &st, AT_SYMLINK_NOFOLLOW) == 0);
        if (S_ISDIR(st.st_mode)) {
            line("{\"check\":\"%s\",\"path\":\"%s\",\"kind\":\"dir\"}\n", step_names[step], rel);
            int child = openat(dirfd(d), name, O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC); need(child >= 0);
            walk(child, rel, at + n, depth + 1);
        } else if (S_ISREG(st.st_mode)) {
            char digest[65]; int f = openat(dirfd(d), name, O_RDONLY | O_NOFOLLOW | O_CLOEXEC); need(f >= 0);
            fd_digest(f, digest); need(close(f) == 0);
            line("{\"check\":\"%s\",\"path\":\"%s\",\"kind\":\"file\",\"sha256\":\"%s\"}\n", step_names[step], rel, digest);
        } else {
            line("{\"check\":\"%s\",\"path\":\"%s\",\"kind\":\"other\"}\n", step_names[step], rel);
        }
        rel[len] = 0; listed++;
    }
    need(closedir(d) == 0);
}
static void list_root(const char *path, const char *prefix) {
    char rel[REL_SIZE]; size_t n = strlen(prefix); need(n < sizeof(rel)); memcpy(rel, prefix, n + 1);
    int fd = open(path, O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC); need(fd >= 0);
    walk(fd, rel, n, 1);
}
static void list_end(void) { line("{\"check\":\"%s\",\"count\":%d}\n", step_names[step], listed); listed = 0; step = NO_STEP; }

/* Wait for a name the verifier creates on the host: at most 3000 x 20 ms. */
static void wait_for(const char *path) {
    struct stat st;
    for (int i = 0; i < 3000; i++) {
        if (stat(path, &st) == 0) return;
        need(errno == ENOENT);
        struct timespec nap = {0, 20 * 1000 * 1000}; nanosleep(&nap, NULL);
    }
    need(0);
}
/* tree-ro: /data/ro is a whole host tree, read-only. The listing must equal
 * the host tree without its symlinks, inner mount and .iii names; every
 * hidden name is ENOENT; every change is EROFS. */
static const char *const ro_hidden[] = {"/data/ro/link-out", "/data/ro/a/link-file", "/data/ro/a/.iii",
    "/data/ro/a/.iii/secret", "/data/ro/a/b/.IIi", "/data/ro/mnt", "/data/ro/mnt/inner.txt"};
static void tree_ro(int sock) {
    lines_start(sock); struct stat st;
    step = RO_TREE; list_root("/data/ro", ""); list_end();
    step = RO_HIDDEN;
    for (size_t i = 0; i < sizeof(ro_hidden) / sizeof(ro_hidden[0]); i++) {
        fails(lstat(ro_hidden[i], &st), ENOENT); fails(stat(ro_hidden[i], &st), ENOENT);
    }
    pass();
    step = RO_CREATE; fails(open("/data/ro/new.txt", O_CREAT | O_EXCL | O_WRONLY | O_CLOEXEC, 0600), EROFS); pass();
    step = RO_MKDIR; fails(mkdir("/data/ro/new-dir", 0700), EROFS); pass();
    step = RO_UNLINK; fails(unlink("/data/ro/a/x"), EROFS); pass();
    step = RO_RENAME; fails(rename("/data/ro/a/x", "/data/ro/a/y"), EROFS); pass();
    step = RO_CHMOD; fails(chmod("/data/ro/a/x", 0600), EROFS); pass();
    step = RO_TRUNCATE; fails(truncate("/data/ro/a/x", 0), EROFS); pass();
    step = RO_OPEN_WRITE; fails(open("/data/ro/a/x", O_WRONLY | O_CLOEXEC), EROFS); pass();
    /* Live: after this read the verifier rewrites live.txt in place and adds
     * live-new.txt, then live.done. The view must show both, not a copy. */
    step = LIVE_READ; digest_line("/data/ro/live.txt");
    step = LIVE_WAIT; wait_for("/data/ro/live.done"); pass();
    step = LIVE_REREAD; digest_line("/data/ro/live.txt");
    step = LIVE_NEW; DIR *d = opendir("/data/ro"); need(d != NULL); int listed_new = 0;
    for (;;) {
        errno = 0; struct dirent *e = readdir(d);
        if (!e) { need(errno == 0); break; }
        if (!strcmp(e->d_name, "live-new.txt")) listed_new = 1;
    }
    need(closedir(d) == 0 && listed_new); digest_line("/data/ro/live-new.txt");
}
/* The move-out: the peer holds moving/f open for write and moving as its
 * working directory, then creates moving/step1. The verifier moves moving
 * out of the folder on the host and creates step1.done at the folder root;
 * the held descriptor must then fail and moving must be gone. */
static void move_out(void) {
    struct stat st;
    step = MOVE_OPEN; int fd = open("/data/rw/moving/f", O_WRONLY | O_CLOEXEC); need(fd >= 0);
    need(chdir("/data/rw/moving") == 0); pass();
    step = MOVE_STEP1; int s = open("step1", O_CREAT | O_EXCL | O_WRONLY | O_CLOEXEC, 0644); need(s >= 0 && close(s) == 0);
    pass();
    step = MOVE_WAIT; wait_for("/data/rw/step1.done"); pass();
    step = MOVE_WRITE; pattern_block("moved"); pattern_chunk(0);
    ssize_t n = pwrite(fd, block, MIB, 0); need(n == -1 && (errno == ESTALE || errno == EIO)); pass();
    step = MOVE_GONE; fails(stat("/data/rw/moving", &st), ENOENT); need(chdir("/") == 0);
    close(fd); /* Its result is the stale object's, not evidence. */
    pass();
}
/* tree-rw: /data/rw is a whole host tree, read-write. */
static void tree_rw(int sock) {
    lines_start(sock); struct stat st;
    step = RW_CREATE; write_file("/data/rw/created.txt", "created.txt", 64); pass();
    step = RW_MKDIR;
    need(mkdir("/data/rw/m1", 0755) == 0 && mkdir("/data/rw/m1/m2", 0755) == 0 &&
         mkdir("/data/rw/m1/m2/m3", 0755) == 0 && mkdir("/data/rw/m1/m2/m3/m4", 0755) == 0);
    pass();
    step = RW_WRITE; int fd = open("/data/rw/m1/m2/m3/m4/ten.bin", O_CREAT | O_EXCL | O_WRONLY | O_CLOEXEC, 0644);
    need(fd >= 0); write_pattern(fd, "ten.bin", 10 * MIB); pass();
    step = RW_FSYNC; need(fsync(fd) == 0 && close(fd) == 0); pass();
    step = RW_TRUNCATE; need(truncate("/data/rw/a/b/file-08", 5) == 0);
    need(stat("/data/rw/a/b/file-08", &st) == 0 && st.st_size == 5); pass();
    step = RW_RENAME_FILE; need(rename("/data/rw/a/file-04", "/data/rw/p/file-04") == 0); pass();
    step = RW_RENAME_DIR; need(rename("/data/rw/p/q", "/data/rw/a/q") == 0); pass();
    step = RW_UNLINK; need(unlink("/data/rw/file-00") == 0); pass();
    step = RW_RMDIR; need(rmdir("/data/rw/empty") == 0); pass();
    /* chmod 4755, after the host has read the mode (one byte 'S'): EPERM with
     * the mode unchanged. Transitional, until workers#2316 merges: success
     * with the set-ID bits cleared (0755). */
    step = RW_SETID; unsigned char go; getbytes(sock, &go, 1); need(go == 'S');
    need(stat("/data/rw/created.txt", &st) == 0);
    mode_t was = st.st_mode & 07777; int rc = chmod("/data/rw/created.txt", 04755), e = errno;
    need(stat("/data/rw/created.txt", &st) == 0);
    need(rc == 0 ? (st.st_mode & 07777) == 0755 : rc == -1 && e == EPERM && (st.st_mode & 07777) == was);
    line("{\"check\":\"%s\",\"setid\":\"%s\"}\n", step_names[step], rc ? "refused" : "cleared");
    step = NO_STEP;
    step = RW_SYMLINK; fails(symlink("created.txt", "/data/rw/link"), EPERM); pass();
    step = RW_LINK; fails(link("/data/rw/created.txt", "/data/rw/hard"), EPERM); pass();
    step = RW_MKFIFO; fails(mkfifo("/data/rw/fifo", 0600), EPERM); pass();
    step = RW_RESERVED;
    fails(open("/data/rw/.iii", O_CREAT | O_EXCL | O_WRONLY | O_CLOEXEC, 0600), EACCES);
    fails(open("/data/rw/a/b/.iii", O_CREAT | O_EXCL | O_WRONLY | O_CLOEXEC, 0600), EACCES);
    pass();
    step = RW_SHARED_WRITE; fails(open("/data/rw/shared", O_WRONLY | O_CLOEXEC), EPERM); pass();
    step = RW_SHARED_READ; digest_line("/data/rw/shared");
    move_out();
    step = RW_TREE; list_root("/data/rw", ""); list_end();
}
/* big-file: a sequential read of the whole RO file, then BIG_MIB MiB
 * written into the RW folder and synced. */
static void big_file(int sock, const char *want) {
    lines_start(sock); char d[65];
    step = BIG_READ; int fd = open("/data/big/big.bin", O_RDONLY | O_CLOEXEC); need(fd >= 0);
    fd_digest(fd, d); need(close(fd) == 0 && !strcmp(d, want));
    line("{\"check\":\"%s\",\"sha256\":\"%s\"}\n", step_names[step], d); step = NO_STEP;
    step = BIG_WRITE; fd = open("/data/bigw/out.bin", O_CREAT | O_EXCL | O_WRONLY | O_CLOEXEC, 0644); need(fd >= 0);
    write_pattern(fd, "out.bin", (size_t)BIG_MIB * MIB); pass();
    step = BIG_FSYNC; need(fsync(fd) == 0 && close(fd) == 0); pass();
}
/* many-folders: /data/f00 to /data/f39, each its own host tree. */
static void folder_path(char *out, int j, const char *rest) {
    int k = snprintf(out, PATH_SIZE, "/data/f%02d%s", j, rest); need(k > 0 && k < PATH_SIZE);
}
static void many_folders(int sock) {
    lines_start(sock); char path[PATH_SIZE], to[PATH_SIZE], tag[8];
    step = FOLDERS_TREE;
    for (int j = 0; j < FOLDERS; j++) {
        folder_path(path, j, ""); need(snprintf(tag, sizeof(tag), "f%02d", j) == 3); list_root(path, tag);
    }
    list_end();
    for (int j = 0; j < FOLDERS; j++) {
        folder_path(path, j, "/new.txt");
        if (j % RW_FOLDER_EVERY) {
            step = FOLDER_RO; fails(open(path, O_CREAT | O_EXCL | O_WRONLY | O_CLOEXEC, 0600), EROFS); pass();
            continue;
        }
        step = FOLDER_RW; need(snprintf(tag, sizeof(tag), "f%02d", j) == 3); write_file(path, tag, 64);
        folder_path(to, j, "/a/renamed.txt"); need(rename(path, to) == 0); pass();
    }
    step = CROSS_RENAME; int fd = open("/data/f00/x", O_CREAT | O_EXCL | O_WRONLY | O_CLOEXEC, 0644);
    need(fd >= 0 && close(fd) == 0); fails(rename("/data/f00/x", "/data/f04/x"), EXDEV); pass();
}
/* mixed: an RO and an RW folder with exact A (RO) and B (RW) in one run. */
static void mixed(int sock, int jail) {
    lines_start(sock);
    step = RO_TREE; list_root("/data/ro", ""); list_end();
    step = RO_CREATE; fails(open("/data/ro/new.txt", O_CREAT | O_EXCL | O_WRONLY | O_CLOEXEC, 0600), EROFS); pass();
    step = RW_CREATE; write_file("/data/rw/x", "x", 64); pass();
    step = CROSS_RENAME; fails(rename("/data/rw/x", "/data/ro/x"), EXDEV); pass();
    step = RW_RENAME_FILE; need(rename("/data/rw/x", "/data/rw/a/x") == 0); pass();
    step = READ_A; digest_line("/data/a");
    step = REFUSE_WRITE_A; refused("/data/a", O_WRONLY); pass();
    if (jail) { contract_b(); step = CONTRACT_B; pass(); }
    step = WRITE_B; int fd = open("/data/b", O_RDWR | O_CLOEXEC); need(fd >= 0);
    pattern_block("b"); pattern_chunk(0); need(pwrite(fd, block, 64, 0) == 64 && close(fd) == 0); pass();
    step = RW_TREE; list_root("/data/rw", ""); list_end();
}
/* On the jail (every arch but x86_64, as witness.py) the workload holds no
 * group, or only the jail's gid 0: a host group kept past the launcher shows
 * as itself or as the overflow gid 65534. The VM's guest groups are its own. */
static int groups_ok(const char *machine, int n, const gid_t *list) {
    if (!strcmp(machine, "x86_64")) return 1;
    if (n < 0) return 0;
    for (int i = 0; i < n; i++) if (list[i] != 0) return 0;
    return 1;
}
static void jail_groups(void) {
    struct utsname u; need(uname(&u) == 0);
    gid_t list[64]; int n = getgroups(64, list);
    need(groups_ok(u.machine, n, list));
}
/* A count from the harness's env: exactly the lane's constant, in decimal. */
static int count_is(const char *s, int want) {
    char text[16]; int n = snprintf(text, sizeof(text), "%d", want);
    return n > 0 && (size_t)n < sizeof(text) && !strcmp(s, text);
}
int main(void) {
    int sock=dial("ALLOW_PORT"); need(sock>=0);
    struct timeval io_limit = { .tv_sec = 45 }; need(setsockopt(sock,SOL_SOCKET,SO_RCVTIMEO,&io_limit,sizeof(io_limit))==0);
    need(setsockopt(sock,SOL_SOCKET,SO_SNDTIMEO,&io_limit,sizeof(io_limit))==0);
    unsigned char challenge[16]; getbytes(sock,challenge,sizeof(challenge)); need(dial("DENY_PORT")==-1);
    putbytes(sock,challenge,sizeof(challenge));
    /* Before any lane: the jail's groups. */
    peer = sock; step = GROUPS; jail_groups();
    /* The harness names the lane with its env; each value is fixed. A wrong
     * env sends a frame. */
    step = SELECT_LANE;
    const char *ro = getenv("TREE_RO"), *rw = getenv("TREE_RW"), *move = getenv("MOVE_STEP"),
        *big = getenv("BIG_FILE"), *big_sha = getenv("BIG_FILE_SHA256"), *big_mib = getenv("BIG_WRITE_MIB"),
        *files = getenv("EXACT_FILES"), *many_files = getenv("MANY_FILES"), *many_dirs = getenv("MANY_FOLDERS"),
        *live = getenv("LIVE_STEP");
    unsigned lane = (ro ? 1u : 0) | (rw ? 2u : 0) | (move ? 4u : 0) | (big ? 8u : 0) | (big_sha ? 16u : 0)
        | (big_mib ? 32u : 0) | (files ? 64u : 0) | (many_files ? 128u : 0) | (many_dirs ? 256u : 0)
        | (live ? 512u : 0);
    switch (lane) {
    case 1 | 512: need(!strcmp(ro, "/data/ro") && !strcmp(live, "1")); tree_ro(sock); break;
    case 2 | 4: need(!strcmp(rw, "/data/rw") && !strcmp(move, "1")); tree_rw(sock); break;
    case 8 | 16 | 32:
        need(!strcmp(big, "/data/big/big.bin") && is_digest(big_sha) && count_is(big_mib, BIG_MIB));
        big_file(sock, big_sha); break;
    case 128: need(count_is(many_files, FILES)); many(sock); break;
    case 256: need(count_is(many_dirs, FOLDERS)); many_folders(sock); break;
    case 1 | 2 | 64:
        need(!strcmp(ro, "/data/ro") && !strcmp(rw, "/data/rw") && (!strcmp(files, "1") || !strcmp(files, "rw")));
        mixed(sock, !strcmp(files, "rw")); break;
    case 64:
        if (!strcmp(files, "ro")) exact_ro(sock);
        else if (!strcmp(files, "rw")) exact(sock, 1);
        else { need(!strcmp(files, "1")); exact(sock, 0); }
        break;
    default: need(0);
    }
    /* Stay live until the supervisor stops this exact instance; no successful timeout. */
    step = NO_STEP;
    struct timeval no_limit = {0}; need(setsockopt(sock,SOL_SOCKET,SO_RCVTIMEO,&no_limit,sizeof(no_limit))==0);
    char end; ssize_t n; do {n=read(sock,&end,1);} while(n<0 && errno==EINTR);
    need(n==0); return 0;
}
