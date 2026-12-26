/* A stand-in engine: constructors and a JNI_OnLoad that use the imports the
 * real one does. Built by build.sh; run by tests/load.rs. A failed check
 * calls abort(), which stops the run by name. */
typedef unsigned long size_t;
typedef __builtin_va_list va_list;

extern int snprintf(char *, size_t, const char *, ...);
extern int vsnprintf(char *, size_t, const char *, va_list);
extern int strcmp(const char *, const char *);
extern size_t strlen(const char *);
extern void *memcpy(void *, const void *, size_t);
extern void *memmove(void *, const void *, size_t);
extern void *memset(void *, int, size_t);
extern void *fopen(const char *, const char *);
extern char *fgets(char *, int, void *);
extern int fclose(void *);
extern int open(const char *, int, ...);
extern long read(int, void *, size_t);
extern int close(int);
extern int pthread_mutex_lock(void *);
extern int pthread_mutex_unlock(void *);
extern int pthread_mutex_trylock(void *);
extern int pthread_once(int *, void (*)(void));
extern int pthread_key_create(unsigned *, void (*)(void *));
extern int pthread_setspecific(unsigned, const void *);
extern void *pthread_getspecific(unsigned);
extern void *mmap(void *, size_t, int, int, int, long);
extern int mprotect(void *, size_t, int);
extern int munmap(void *, size_t);
extern float powf(float, float);
extern void sincos(double, double *, double *);
extern long time(long *);
extern int clock_gettime(int, long *);
extern unsigned long getauxval(unsigned long);
extern long sysconf(int);
extern void *dlopen(const char *, int);
extern void *dlsym(void *, const char *);
extern int __system_property_get(const char *, char *);
extern long strtol(const char *, char **, int);
extern unsigned long strtoul(const char *, char **, int);
extern double strtod(const char *, char **);
extern int strerror_r(int, char *, size_t);
extern int memcmp(const void *, const void *, size_t);
extern void *__sF;
extern unsigned long __stack_chk_guard;
extern void abort(void) __attribute__((noreturn));
extern int __android_log_print(int, const char *, const char *, ...);
extern int __gcov_flush(void) __attribute__((weak));

#define CHECK(x) do { if (!(x)) { __android_log_print(6, "fixture", "failed at line %d", __LINE__); abort(); } } while (0)

static int built;
static int onces;
static void once_init(void) { onces++; }

__attribute__((constructor)) static void first(void) { built = 1; }

static int listed(char *out, size_t n, const char *fmt, ...) {
    va_list ap;
    __builtin_va_start(ap, fmt);
    int r = vsnprintf(out, n, fmt, ap);
    __builtin_va_end(ap);
    return r;
}

static void check_libc(void) {
    char b[256];
    char *end;
    CHECK(built == 1);
    CHECK(!__gcov_flush);
    CHECK(__stack_chk_guard != 0);
    CHECK(snprintf(b, sizeof b, "%s=%d %5.2f|%-4u|%04x %lld %c%%", "a", -7, 3.14159, 9u, 255, -1LL, 'z') > 0);
    CHECK(strcmp(b, "a=-7  3.14|9   |00ff -1 z%") == 0);
    /* Nine integers and nine doubles: both spill onto the stack. */
    listed(b, sizeof b, "%d%d%d%d%d%d%d%d%d %g%g%g%g%g%g%g%g%g",
           1, 2, 3, 4, 5, 6, 7, 8, 9, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0);
    CHECK(strcmp(b, "123456789 123456789") == 0);
    CHECK(snprintf(b, 4, "%s", "abcdefgh") == 8 && strcmp(b, "abc") == 0);
    char big[512];
    memset(big, 'x', sizeof big);
    memcpy(b, big, 200);
    memmove(b + 1, b, 199);
    CHECK(b[199] == 'x');

    void *f = fopen("/proc/cpuinfo", "r");
    CHECK(f && fgets(b, sizeof b, f) && strcmp(b, "processor\t: 0\n") == 0);
    fclose(f);
    CHECK(!fopen("/nowhere", "r"));
    int fd = open("/sys/devices/system/cpu/present", 0);
    CHECK(fd >= 0 && read(fd, b, sizeof b) >= 2 && b[0] == '0' && b[1] == '-');
    close(fd);

    static long mutex[5];
    static long recursive[5] = {0x4000};
    CHECK(pthread_mutex_lock(mutex) == 0);
    CHECK(pthread_mutex_trylock(mutex) == 16);
    CHECK(pthread_mutex_unlock(mutex) == 0);
    CHECK(pthread_mutex_lock(recursive) == 0 && pthread_mutex_lock(recursive) == 0);
    CHECK(pthread_mutex_unlock(recursive) == 0 && pthread_mutex_unlock(recursive) == 0);
    static int once;
    pthread_once(&once, once_init);
    pthread_once(&once, once_init);
    CHECK(onces == 1);
    unsigned key;
    CHECK(pthread_key_create(&key, 0) == 0);
    pthread_setspecific(key, b);
    CHECK(pthread_getspecific(key) == b);

    char *p = mmap(0, 8192, 3, 0x22, -1, 0);
    CHECK(p != (void *)-1);
    p[0] = 1;
    p[8191] = 2;
    CHECK(mprotect(p, 4096, 1) == 0 && p[0] == 1);
    CHECK(munmap(p, 8192) == 0);

    CHECK(powf(2.0f, 10.0f) == 1024.0f);
    double s, c;
    sincos(0.0, &s, &c);
    CHECK(s == 0.0 && c == 1.0);
    long ts[2], mono[2];
    CHECK(time(0) > 1700000000);
    CHECK(clock_gettime(0, ts) == 0 && ts[0] > 1700000000);
    CHECK(clock_gettime(1, mono) == 0 && mono[0] >= 0);
    CHECK(getauxval(6) == 4096 && (getauxval(16) & 2) && !(getauxval(16) & 256));
    CHECK(sysconf(39) == 4096 && sysconf(97) >= 1);
    CHECK(__system_property_get("ro.build.version.sdk", b) == 2 && strcmp(b, "33") == 0);
    CHECK(strtol("  -42x", &end, 10) == -42 && *end == 'x');
    CHECK(strtoul("0xff", 0, 0) == 255 && strtod("2.5e2z", &end) == 250.0 && *end == 'z');
    CHECK(strerror_r(2, b, sizeof b) == 0 && strcmp(b, "No such file or directory") == 0);
    int random = open("/dev/urandom", 0);
    CHECK(random >= 0 && read(random, big, 64) == 64 && memcmp(big, big + 32, 32) != 0);
    void *libm = dlopen("libm.so", 2);
    CHECK(libm && dlsym(libm, "powf") && !dlsym(libm, "no_such_function"));
    CHECK(!dlopen("libabsent.so", 2));
}

/* Files, directories, sockets, events, time and the rest of what startup
 * reaches. Numbers are arm64 Linux's. */
extern int mkdir(const char *, int);
extern int rmdir(const char *);
extern int unlink(const char *);
extern int rename(const char *, const char *);
extern long write(int, const void *, size_t);
extern long lseek(int, long, int);
extern long pread(int, void *, size_t, long);
extern int fstat(int, void *);
extern int stat(const char *, void *);
extern void *opendir(const char *);
extern void *readdir(void *);
extern int closedir(void *);
extern size_t fread(void *, size_t, size_t, void *);
extern size_t fwrite(const void *, size_t, size_t, void *);
extern int fseek(void *, long, int);
extern long ftell(void *);
extern int *__errno(void);
extern int sscanf(const char *, const char *, ...);
extern int fscanf(void *, const char *, ...);
extern int socket(int, int, int);
extern int bind(int, const void *, unsigned);
extern int getsockname(int, void *, unsigned *);
extern int connect(int, const void *, unsigned);
extern long sendto(int, const void *, size_t, int, const void *, unsigned);
extern long recvfrom(int, void *, size_t, int, void *, unsigned *);
extern int epoll_create1(int);
extern int epoll_ctl(int, int, int, void *);
extern int epoll_wait(int, void *, int, int);
extern int eventfd(unsigned, int);
extern int timerfd_create(int, int);
extern int timerfd_settime(int, int, const void *, void *);
extern int poll(void *, unsigned long, int);
extern int getaddrinfo(const char *, const char *, const void *, void **);
extern void freeaddrinfo(void *);
extern long mktime(void *);
extern void *gmtime_r(const long *, void *);
extern size_t strftime(char *, size_t, const char *, const void *);
extern int setjmp(long *) __attribute__((returns_twice));
extern void longjmp(long *, int) __attribute__((noreturn));
extern void qsort(void *, size_t, size_t, int (*)(const void *, const void *));
extern int pthread_create(unsigned long *, const void *, void *(*)(void *), void *);
extern int pthread_join(unsigned long, void **);
extern int pthread_attr_init(void *);
extern int pthread_rwlock_rdlock(void *);
extern int pthread_rwlock_trywrlock(void *);
extern int pthread_rwlock_unlock(void *);
extern float erfcf(float);
extern size_t strcspn(const char *, const char *);
extern int dl_iterate_phdr(int (*)(void *, size_t, void *), void *);

static int by_value(const void *a, const void *b) { return *(const int *)a - *(const int *)b; }
static void *doubled(void *p) { return (void *)((long)p * 2); }

static void check_files(void) {
    char b[256];
    unsigned char st[128];
    CHECK(mkdir("/cordialwin/t", 0700) == 0 || *__errno() == 17);
    int fd = open("/cordialwin/t/a", 0101 | 01000, 0600);
    CHECK(fd >= 0 && write(fd, "one two 3\n", 10) == 10 && close(fd) == 0);
    CHECK(rename("/cordialwin/t/a", "/cordialwin/t/b") == 0);
    CHECK(stat("/cordialwin/t/b", st) == 0 && *(long *)(st + 48) == 10 && (*(unsigned *)(st + 16) & 0170000) == 0100000);
    CHECK(stat("/cordialwin/t", st) == 0 && (*(unsigned *)(st + 16) & 0170000) == 040000);
    CHECK(stat("/etc/passwd", st) == -1 && *__errno() == 2);
    CHECK(open("/cordialwin/../etc/passwd", 0) == -1);
    fd = open("/cordialwin/t/b", 2);
    CHECK(fd >= 0 && pread(fd, b, 3, 4) == 3 && memcmp(b, "two", 3) == 0);
    CHECK(lseek(fd, 0, 2) == 10 && fstat(fd, st) == 0 && *(long *)(st + 48) == 10);
    close(fd);
    void *f = fopen("/cordialwin/t/b", "r");
    char w1[8], w2[8];
    int n = 0;
    CHECK(f && fscanf(f, "%7s %7s %d", w1, w2, &n) == 3 && n == 3 && strcmp(w2, "two") == 0);
    CHECK(fseek(f, 4, 0) == 0 && fread(b, 1, 3, f) == 3 && ftell(f) == 7);
    fclose(f);
    f = fopen("/cordialwin/t/b", "a");
    CHECK(f && fwrite("four", 1, 4, f) == 4 && fclose(f) == 0);
    CHECK(stat("/cordialwin/t/b", st) == 0 && *(long *)(st + 48) == 14);
    void *d = opendir("/cordialwin/t");
    CHECK(d);
    int found = 0;
    for (unsigned char *e; (e = readdir(d));)
        if (strcmp((char *)e + 19, "b") == 0 && e[18] == 8) found = 1;
    CHECK(found && closedir(d) == 0);
    CHECK(unlink("/cordialwin/t/b") == 0 && rmdir("/cordialwin/t") == 0);
}

static void check_network(void) {
    /* sockaddr_in for 127.0.0.1, any port. */
    unsigned char a[16] = {2, 0, 0, 0, 127, 0, 0, 1}, from[16];
    unsigned len = 16, flen = 16;
    int s = socket(2, 2, 0), t = socket(2, 2 | 04000, 0);
    CHECK(s >= 0 && t >= 0 && bind(s, a, 16) == 0 && getsockname(s, a, &len) == 0);
    char b[16];
    CHECK(recvfrom(t, b, sizeof b, 0, 0, 0) == -1 && *__errno() == 11);
    struct { unsigned events, pad; unsigned long data; } ev = {1 | (1u << 31), 0, 77}, out[4];
    int ep = epoll_create1(0);
    CHECK(ep >= 0 && epoll_ctl(ep, 1, s, &ev) == 0 && epoll_wait(ep, out, 4, 0) == 0);
    CHECK(sendto(t, "ping", 4, 0, a, 16) == 4);
    CHECK(epoll_wait(ep, out, 4, 2000) == 1 && out[0].data == 77 && (out[0].events & 1));
    /* Edge-triggered: not said twice. */
    CHECK(epoll_wait(ep, out, 4, 0) == 0);
    CHECK(recvfrom(s, b, sizeof b, 0, from, &flen) == 4 && memcmp(b, "ping", 4) == 0 && from[4] == 127);

    int e = eventfd(0, 04000);
    unsigned long v = 3;
    ev.events = 1;
    ev.data = 5;
    CHECK(e >= 0 && epoll_ctl(ep, 1, e, &ev) == 0 && write(e, &v, 8) == 8);
    CHECK(epoll_wait(ep, out, 4, 1000) == 1 && out[0].data == 5);
    v = 0;
    CHECK(read(e, &v, 8) == 8 && v == 3 && read(e, &v, 8) == -1);
    int tm = timerfd_create(1, 0);
    long spec[4] = {0, 0, 0, 20000000};
    CHECK(tm >= 0 && timerfd_settime(tm, 0, spec, 0) == 0);
    CHECK(read(tm, &v, 8) == 8 && v == 1);
    struct { int fd; short events, revents; } p = {s, 4, 0};
    CHECK(poll(&p, 1, 0) == 1 && (p.revents & 4));
    void *list = 0;
    CHECK(getaddrinfo("localhost", "80", 0, &list) == 0 && list);
    freeaddrinfo(list);
    close(s);
    close(t);
    close(e);
    close(tm);
    close(ep);
}

static int headers(void *info, size_t size, void *data) {
    *(int *)data = *(unsigned short *)((char *)info + 24);
    return 1;
}

static void check_rest(void) {
    long t = 1798048081;
    int tm[14];
    char b[64];
    CHECK(gmtime_r(&t, tm) && mktime(tm) == t);
    CHECK(strftime(b, sizeof b, "%Y-%m-%d %H:%M", tm) == 16 && strcmp(b, "2026-12-23 17:48") == 0);
    int x, y;
    CHECK(sscanf("10:20", "%d:%d", &x, &y) == 2 && x == 10 && y == 20);
    long env[32];
    static int again;
    int r = setjmp(env);
    if (!r) longjmp(env, 7);
    CHECK(r == 7);
    int list[9] = {5, 3, 9, 1, 8, 2, 7, 4, 6};
    qsort(list, 9, sizeof *list, by_value);
    for (int i = 0; i < 9; i++) CHECK(list[i] == i + 1);
    unsigned long th;
    void *got = 0;
    CHECK(pthread_create(&th, 0, doubled, (void *)21) == 0 && pthread_join(th, &got) == 0 && got == (void *)42);
    unsigned char attr[56];
    CHECK(pthread_attr_init(attr) == 0 && pthread_create(&th, attr, doubled, 0) == 0 && pthread_join(th, 0) == 0);
    static long rw[7];
    CHECK(pthread_rwlock_rdlock(rw) == 0 && pthread_rwlock_trywrlock(rw) == 16 && pthread_rwlock_unlock(rw) == 0);
    CHECK(pthread_rwlock_trywrlock(rw) == 0 && pthread_rwlock_unlock(rw) == 0);
    CHECK(erfcf(0.0f) > 0.999f && erfcf(0.0f) < 1.001f);
    CHECK(strcspn("abc,def", ",") == 3);
    int count = 0;
    CHECK(dl_iterate_phdr(headers, &count) == 1 && count > 2);
    (void)again;
}

__attribute__((constructor)) static void second(void) {
    check_libc();
    check_files();
    check_network();
    check_rest();
}

/* JNI by table index, as jni.h lays it out. */
typedef void ***Env;
typedef void ***Vm;
#define FN(env, i, type) ((type)((*(env))[i]))

int JNI_OnLoad(Vm vm, void *reserved) {
    Env env = 0;
    CHECK(FN(vm, 6, int (*)(Vm, Env *, int))(vm, &env, 0x10006) == 0 && env);
    /* A class the Java side really has, and a static method on it that
     * answers with a string: the machine's addresses, or an empty one. */
    void *cls = FN(env, 6, void *(*)(Env, const char *))(env, "com/roblox/engine/jni/util/NetworkUtils");
    CHECK(cls);
    void *m = FN(env, 113, void *(*)(Env, void *, const char *, const char *))(
        env, cls, "getPublicIPv4Addresseses", "()Ljava/lang/String;");
    CHECK(m);
    void *str = FN(env, 114, void *(*)(Env, void *, void *, ...))(env, cls, m);
    CHECK(str && FN(env, 168, int (*)(Env, void *))(env, str) >= 0);
    void *made = FN(env, 167, void *(*)(Env, const char *))(env, "hello");
    const char *chars = FN(env, 169, const char *(*)(Env, void *, void *))(env, made, 0);
    CHECK(strlen(chars) == 5 && strcmp(chars, "hello") == 0);
    CHECK(FN(env, 228, int (*)(Env))(env) == 0);
    return 0x10006;
}
