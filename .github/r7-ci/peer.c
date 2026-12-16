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

/* The exact-files step in progress. If it fails, the verifier gets one fixed
 * 16-byte frame "r7-peer-failed" + two digits (this order), never text. */
enum { NO_STEP, READ_A, READ_B, REFUSE_WRITE_A, HIDE_SIBLING, WRITE_REQUEST, HELD_INODE_PWRITE, REFUSE_WRITE_B, REREAD_REQUEST, REREAD_B, OPEN_RW_B, REFUSE_TRUNCATE_B, REFUSE_APPEND_B, REFUSE_CHMOD_B, REFUSE_UTIMES_B, REFUSE_FALLOCATE_B, REFUSE_SHARED_MAP_B };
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
static void notes(int february) {
    DIR *dir = opendir("/notas"); need(dir != NULL); unsigned int jan = 0, feb = 0;
    for (;;) {
        errno = 0; struct dirent *e = readdir(dir);
        if (!e) { need(errno == 0); break; }
        const char *n = e->d_name;
        if (!strcmp(n, ".") || !strcmp(n, "..")) continue;
        if (!strcmp(n, "janeiro.csv")) jan++; else if (!strcmp(n, "fevereiro.csv")) feb++; else need(0);
    }
    need(closedir(dir) == 0 && jan == 1 && feb == (unsigned int)february);
}
static void live(int sock, const char *label) {
    const char prefix[] = "sealed-canary-"; char path[128];
    need(!strncmp(label, prefix, sizeof(prefix)-1) && strlen(label) == sizeof(prefix)-1 + 24);
    for (const char *p=label+sizeof(prefix)-1; *p; p++) need(isxdigit((unsigned char)*p));
    int n = snprintf(path,sizeof(path),"/%s/.iii/protected-marker",label);
    need(n > 0 && (size_t)n < sizeof(path));
    notes(0); hidden("/notas/fevereiro.csv"); file_reply(sock,"/notas/janeiro.csv");
    char event; getbytes(sock,&event,1); need(event=='N');
    notes(1); hidden(path); refused("/notas/fevereiro.csv", O_WRONLY);
    refused("/notas/from-guest.csv", O_CREAT | O_EXCL | O_WRONLY);
    file_reply(sock,"/notas/fevereiro.csv");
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
/* A RO and B RW. The jail lane (EXACT_FILES=rw) also runs contract_b(). Its
 * verifier asks for the write with 'w', so a peer started for the other lane
 * fails at the request. */
static void exact(int sock, int jail) {
    peer = sock;
    step = READ_A; file_reply(sock,"/data/a");
    step = READ_B; file_reply(sock,"/data/b");
    step = REFUSE_WRITE_A; refused("/data/a",O_WRONLY);
    step = HIDE_SIBLING; hidden("/data/sibling");
    if (jail) contract_b();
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
int main(void) {
    int sock=dial("ALLOW_PORT"); need(sock>=0);
    struct timeval io_limit = { .tv_sec = 45 }; need(setsockopt(sock,SOL_SOCKET,SO_RCVTIMEO,&io_limit,sizeof(io_limit))==0);
    need(setsockopt(sock,SOL_SOCKET,SO_SNDTIMEO,&io_limit,sizeof(io_limit))==0);
    unsigned char challenge[16]; getbytes(sock,challenge,sizeof(challenge)); need(dial("DENY_PORT")==-1);
    putbytes(sock,challenge,sizeof(challenge));
    const char *label=getenv("LIVE_NOTES"), *files=getenv("EXACT_FILES");
    if(label && !files) live(sock,label);
    else if(!label && files && !strcmp(files,"ro")) exact_ro(sock);
    else if(!label && files && !strcmp(files,"rw")) exact(sock, 1);
    else {need(!label && files && !strcmp(files,"1")); exact(sock, 0);}
    /* Stay live until the supervisor stops this exact instance; no successful timeout. */
    struct timeval no_limit = {0}; need(setsockopt(sock,SOL_SOCKET,SO_RCVTIMEO,&no_limit,sizeof(no_limit))==0);
    char end; ssize_t n; do {n=read(sock,&end,1);} while(n<0 && errno==EINTR);
    need(n==0); return 0;
}
