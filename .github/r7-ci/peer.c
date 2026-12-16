/* R7 qualification workload. Build this reviewed source as an unprivileged
 * dependency user, before candidate code. All paths and network addresses
 * below belong to the disposable test. No shell, host mount or admin lane. */
#include <arpa/inet.h>
#include <ctype.h>
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/time.h>
#include <unistd.h>

/* The step in progress. If it fails, the verifier gets one fixed 16-byte
 * frame "r7-peer-failed" + two digits (this order), never text. */
enum { NO_STEP, READ_A, READ_B, REFUSE_WRITE_A, HIDE_SIBLING, WRITE_REQUEST, HELD_INODE_PWRITE, REFUSE_WRITE_B, REREAD_REQUEST, REREAD_B, OPEN_RW_B, REFUSE_TRUNCATE_B, REFUSE_APPEND_B, REFUSE_CHMOD_B, REFUSE_UTIMES_B, REFUSE_FALLOCATE_B, REFUSE_SHARED_MAP_B, LIST_FOLDER, HIDE_NOTE, READ_NOTE, NOTE_REQUEST, REFUSE_NOTE_WRITE, HIDE_PROTECTED, READ_FILE, REFUSE_WRITE_FILE, FILES_REQUEST, WRITE_FILE, REREAD_FILE, LIST_FOLDER_AGAIN, READ_NEW_NOTE, SELECT_LANE };
/* The caps of one run (owner decision 2026-12-16): the multi-folder lane has
 * FOLDERS live folders, the many-files lane FILES exact files, RW when
 * i % RW_EVERY == 0. The mixed lane has MIXED_FOLDERS folders and A, B. */
enum { FOLDERS = 32, FILES = 1024, RW_EVERY = 64, MIXED_FOLDERS = 2, PATH_SIZE = 64 };
static int peer = -1, step = NO_STEP;
static void need(int ok) {
    if (ok) return;
    char frame[] = "r7-peer-failed00";
    frame[14] = (char)('0' + step / 10); frame[15] = (char)('0' + step % 10);
    if (peer >= 0 && step != NO_STEP && send(peer, frame, 16, MSG_NOSIGNAL) == 16 && shutdown(peer, SHUT_WR) == 0) {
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
/* Folder i of n: /notas alone, else /notas/0 to /notas/31. A note of
 * several folders carries its folder's number, so a view that shows another
 * folder's note fails its listing. */
static void folder_path(char *out, int n, int i) {
    int k = n == 1 ? snprintf(out, PATH_SIZE, "/notas") : snprintf(out, PATH_SIZE, "/notas/%d", i);
    need(k > 0 && k < PATH_SIZE);
}
static void note_name(char *out, int n, int i, const char *month) {
    int k = n == 1 ? snprintf(out, PATH_SIZE, "%s.csv", month) : snprintf(out, PATH_SIZE, "%s-%02d.csv", month, i);
    need(k > 0 && k < PATH_SIZE);
}
static void note_path(char *out, int n, int i, const char *month) {
    int k = n == 1 ? snprintf(out, PATH_SIZE, "/notas/%s.csv", month)
                   : snprintf(out, PATH_SIZE, "/notas/%d/%s-%02d.csv", i, month, i);
    need(k > 0 && k < PATH_SIZE);
}
static void notes(int n, int i, int with_february) {
    char dir[PATH_SIZE], jan[PATH_SIZE], feb[PATH_SIZE];
    folder_path(dir, n, i); note_name(jan, n, i, "janeiro"); note_name(feb, n, i, "fevereiro");
    DIR *d = opendir(dir); need(d != NULL); unsigned int seen_jan = 0, seen_feb = 0;
    for (;;) {
        errno = 0; struct dirent *e = readdir(d);
        if (!e) { need(errno == 0); break; }
        const char *name = e->d_name;
        if (!strcmp(name, ".") || !strcmp(name, "..")) continue;
        if (!strcmp(name, jan)) seen_jan++; else if (!strcmp(name, feb)) seen_feb++; else need(0);
    }
    need(closedir(d) == 0 && seen_jan == 1 && seen_feb == (unsigned int)with_february);
}
/* The workspace marker the guest must not see. The verifier sends its canary
 * label after the challenge; the harness's LIVE_NOTES must be the same. */
static void marker_path(int sock, const char *env, char *out, size_t size) {
    const char prefix[] = "sealed-canary-"; char label[sizeof(prefix)-1 + 24 + 1];
    peer = sock; step = SELECT_LANE;
    getbytes(sock, label, sizeof(label) - 1); label[sizeof(label) - 1] = 0;
    need(!strncmp(label, prefix, sizeof(prefix)-1) && !strcmp(env, label));
    for (const char *p=label+sizeof(prefix)-1; *p; p++) need(isxdigit((unsigned char)*p));
    int n = snprintf(out,size,"/%s/.iii/protected-marker",label);
    need(n > 0 && (size_t)n < size);
    step = NO_STEP;
}
/* Live read-only folders, before the verifier's 'N': each lists only its
 * January note, which the peer reads. */
static void folders_before(int sock, int n) {
    peer = sock; char path[PATH_SIZE];
    for (int i = 0; i < n; i++) {
        step = LIST_FOLDER; notes(n, i, 0);
        step = HIDE_NOTE; note_path(path, n, i, "fevereiro"); hidden(path);
        step = READ_NOTE; note_path(path, n, i, "janeiro"); file_reply(sock, path);
    }
    step = NO_STEP;
}
/* After 'N' on the same connection: each folder lists its January note and
 * its new February note and refuses a write to either and a new file; the
 * workspace stays hidden. */
static void folders_after(int sock, int n, const char *marker) {
    peer = sock; char path[PATH_SIZE], dir[PATH_SIZE], made[PATH_SIZE + 16];
    step = NOTE_REQUEST; char event; getbytes(sock,&event,1); need(event=='N');
    for (int i = 0; i < n; i++) {
        step = LIST_FOLDER_AGAIN; notes(n, i, 1);
        step = REFUSE_NOTE_WRITE;
        note_path(path, n, i, "janeiro"); refused(path, O_WRONLY);
        note_path(path, n, i, "fevereiro"); refused(path, O_WRONLY);
        folder_path(dir, n, i);
        int k = snprintf(made, sizeof(made), "%s/from-guest.csv", dir); need(k > 0 && (size_t)k < sizeof(made));
        refused(made, O_CREAT | O_EXCL | O_WRONLY);
    }
    step = HIDE_PROTECTED; hidden(marker);
    for (int i = 0; i < n; i++) { step = READ_NEW_NOTE; note_path(path, n, i, "fevereiro"); file_reply(sock, path); }
    step = NO_STEP;
}
static void live(int sock, const char *label, int n) {
    char marker[128]; marker_path(sock, label, marker, sizeof(marker));
    folders_before(sock, n); folders_after(sock, n, marker);
}
/* A call outside the mediated contract (positional reads and writes only).
 * The mediator, the kernel or the jail's own filter refuses it. */
static int beyond(int e) {
    return e == ENOSYS || e == EOPNOTSUPP || e == EPERM || e == EACCES || e == EROFS || e == ENODEV;
}
/* Read-write B on the jail: no truncate, append, mode or time change,
 * allocation or shared mapping reaches the granted file. The verifier also
 * checks its bytes and mode. */
static void contract_b(void) {
    step = OPEN_RW_B; int fd = open("/data/b", O_RDWR | O_CLOEXEC); need(fd >= 0);
    step = REFUSE_TRUNCATE_B;
    int truncating = open("/data/b", O_RDWR | O_TRUNC | O_CLOEXEC); need(truncating == -1 && beyond(errno));
    need(truncate("/data/b", 0) == -1 && beyond(errno));
    need(ftruncate(fd, 0) == -1 && beyond(errno));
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
/* A RO and B RW: the first reads and checks. The jail (EXACT_FILES=rw, and
 * the mixed lane on the jail) also runs contract_b(). */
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
/* Two live folders, A RO and B RW in one run: the folders' first notes, A
 * and B, the folders' new note, then the write into B. */
static void mixed(int sock, const char *label, int jail) {
    char marker[128]; marker_path(sock, label, marker, sizeof(marker));
    folders_before(sock, MIXED_FOLDERS); read_ab(sock, jail);
    folders_after(sock, MIXED_FOLDERS, marker); write_b(sock, jail);
}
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
/* The many-files lane: /data/f0 to /data/f1023, RW when i % 64 == 0 and RO
 * otherwise. Every file is read, every RO file refuses a write open, and
 * each RW file takes the verifier's new bytes in place. The RO files in
 * reread[] are read again: the host replaced them by name and wrote new
 * bytes into the granted objects. */
static int rw_file(int i) { return i % RW_EVERY == 0; }
static const int reread[] = {1, 511, 1023};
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
    unsigned char fresh[FILES / RW_EVERY][16]; getbytes(sock, fresh, sizeof(fresh));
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
/* A count from the harness's env that must equal the lane's constant. */
static int count_is(const char *s, long want) {
    char *end = NULL; errno = 0; long n = strtol(s, &end, 10);
    return *s && !*end && errno == 0 && n == want;
}
int main(void) {
    int sock=dial("ALLOW_PORT"); need(sock>=0);
    struct timeval io_limit = { .tv_sec = 45 }; need(setsockopt(sock,SOL_SOCKET,SO_RCVTIMEO,&io_limit,sizeof(io_limit))==0);
    need(setsockopt(sock,SOL_SOCKET,SO_SNDTIMEO,&io_limit,sizeof(io_limit))==0);
    unsigned char challenge[16]; getbytes(sock,challenge,sizeof(challenge)); need(dial("DENY_PORT")==-1);
    putbytes(sock,challenge,sizeof(challenge));
    /* The harness names the lane: LIVE_NOTES alone, with LIVE_FOLDERS (the
     * folder count), with LIVE_FOLDERS and EXACT_FILES (mixed); MANY_FILES
     * (the file count) alone; EXACT_FILES alone. A wrong env sends a frame. */
    peer = sock; step = SELECT_LANE;
    const char *label=getenv("LIVE_NOTES"), *files=getenv("EXACT_FILES"), *folders=getenv("LIVE_FOLDERS"),
        *many_files=getenv("MANY_FILES");
    if(label && !folders && !files && !many_files) live(sock, label, 1);
    else if(label && folders && !files && !many_files) {need(count_is(folders, FOLDERS)); live(sock, label, FOLDERS);}
    else if(label && folders && files && !many_files) {
        need(count_is(folders, MIXED_FOLDERS) && (!strcmp(files,"1") || !strcmp(files,"rw")));
        mixed(sock, label, !strcmp(files,"rw"));
    }
    else if(!label && !folders && !files && many_files) {need(count_is(many_files, FILES)); many(sock);}
    else if(!label && !folders && !many_files && files && !strcmp(files,"ro")) exact_ro(sock);
    else if(!label && !folders && !many_files && files && !strcmp(files,"rw")) exact(sock, 1);
    else {need(!label && !folders && !many_files && files && !strcmp(files,"1")); exact(sock, 0);}
    /* Stay live until the supervisor stops this exact instance; no successful timeout. */
    struct timeval no_limit = {0}; need(setsockopt(sock,SOL_SOCKET,SO_RCVTIMEO,&no_limit,sizeof(no_limit))==0);
    char end; ssize_t n; do {n=read(sock,&end,1);} while(n<0 && errno==EINTR);
    need(n==0); return 0;
}
