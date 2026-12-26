// SPDX-License-Identifier: GPL-3.0-or-later
// Mac test program for folders, files and waiting. Returns 100, or the first
// failing check.

typedef struct {
    unsigned long long ino, seek;
    unsigned short length, name_length;
    unsigned char kind;
    char name[1024];
} Dirent;
typedef struct {
    long seconds, nanoseconds;
} Time;
typedef struct {
    long opaque[8];
} Mutex;
typedef struct {
    long opaque[6];
} Cond;

extern int mkdir(const char* path, int mode);
extern int chdir(const char* path);
extern char* getcwd(char* to, unsigned long room);
extern int mkstemp(char* pattern);
extern long pwrite(int fd, const void* from, unsigned long n, long at);
extern long pread(int fd, void* to, unsigned long n, long at);
extern int close(int fd);
extern int unlink(const char* path);
extern void* opendir(const char* path) __asm__("_opendir$INODE64");
extern Dirent* readdir(void* dir) __asm__("_readdir$INODE64");
extern int closedir(void* dir);
extern int strcmp(const char* a, const char* b);
extern int strncmp(const char* a, const char* b, unsigned long n);
extern char* strndup(const char* text, unsigned long most);
extern int setenv(const char* name, const char* value, int overwrite);
extern char* getenv(const char* name);
extern int pthread_mutex_init(Mutex* mutex, const void* attributes);
extern int pthread_mutex_lock(Mutex* mutex);
extern int pthread_mutex_unlock(Mutex* mutex);
extern int pthread_cond_init(Cond* cond, const void* attributes);
extern int pthread_cond_timedwait_relative_np(Cond* cond, Mutex* mutex, const Time* wait);
extern int __ulock_wait(unsigned operation, void* address, unsigned long long value, unsigned timeout);

extern int sscanf(const char* text, const char* format, ...);
extern unsigned long mbrtowc_l(int* to, const char* from, unsigned long n, void* state, void* locale);
extern long wcstol(const int* text, int** end, int base);
extern int semaphore_create(unsigned task, unsigned* semaphore, int policy, int value);
extern int semaphore_signal(unsigned semaphore);
extern int semaphore_wait(unsigned semaphore);
extern unsigned mach_task_self_;
extern __int128 __divti3(__int128 a, __int128 b);

extern int socketpair(int family, int kind, int protocol, int fds[2]);
extern long read(int fd, void* to, unsigned long n);
extern int fork(void);
extern int waitpid(int pid, int* status, int options);
extern int bootstrap_look_up(unsigned port, const char* name, unsigned* found);
extern unsigned bootstrap_port;
extern int mach_msg(void* message, int options, unsigned send, unsigned room, unsigned on, unsigned timeout,
                    unsigned notify);

// The handshake Roblox's crash reporter makes with the handler it starts.
static int handshake(void) {
    int pair[2];
    if (socketpair(1, 1, 0, pair) != 0) return 0;
    int child = fork();
    int status = 1;
    if (child <= 0 || waitpid(child, &status, 0) != child || status != 0) return 0;
    close(pair[1]);
    unsigned long long token = 0;
    unsigned length = 0;
    char name[64] = {0};
    if (read(pair[0], &token, 8) != 8 || read(pair[0], &length, 4) != 4 || length >= sizeof name) return 0;
    if (read(pair[0], name, length) != length) return 0;
    unsigned port = 0;
    if (bootstrap_look_up(bootstrap_port, name, &port) != 0 || port == 0) return 0;
    unsigned message[8] = {0x13, sizeof message, port, 0};
    return mach_msg(message, 1, sizeof message, 0, 0, 0, 0) == 0;
}

extern int open(const char* path, int flags, ...);
extern int _NSGetExecutablePath(char* to, unsigned* size);
extern char* getenv(const char* name);
extern int access(const char* path, int mode);

extern int fstat(int fd, void* about) __asm("_fstat$INODE64");

// The paths Mac code is told must look like Mac paths and still work.
static int paths(void) {
    char program[1024];
    unsigned size = sizeof program;
    char* home = getenv("HOME");
    if (_NSGetExecutablePath(program, &size) != 0 || program[0] != '/' || access(program, 0) != 0) return 0;
    if (home == 0 || home[0] != '/' || access(home, 0) != 0) return 0;
    int random = open("/dev/urandom", 0);
    unsigned long long bytes[2] = {0, 0};
    // Darwin's 64-bit struct stat: the mode is the two bytes at offset 4.
    unsigned short about[72] = {0};
    int device = fstat(random, about) == 0 && (about[2] & 0170000) == 0020000;
    int got = device && random >= 0 && read(random, bytes, sizeof bytes) == sizeof bytes;
    close(random);
    return got && (bytes[0] | bytes[1]) != 0;
}

extern void* mmap(void* at, unsigned long n, int prot, int flags, int fd, long offset);

// A file mapped into memory reads as the file does (Roblox loads its app so).
static int mapped(void) {
    char name[] = "/tmp/mapXXXXXX";
    int fd = mkstemp(name);
    if (fd < 0 || pwrite(fd, "mapped", 6, 0) != 6) return 0;
    const char* at = mmap(0, 4096, 1, 2, fd, 0);
    close(fd);
    return at != (const char*)-1 && strcmp(at, "mapped") == 0;
}

extern int statfs(const char* path, void* about) __asm("_statfs$INODE64");

// The disk has room on it, told in Darwin's layout (block size, then counts).
static int disk(void) {
    static unsigned long long about[271];
    return statfs("/tmp", about) == 0 && (unsigned)about[0] == 4096 && about[1] > 0 && about[1] >= about[3] && about[3] > 0;
}

extern int fcntl(int fd, int command, ...);
extern int fsync(int fd);

// What SQLite needs of files: nobody else's lock, one identity per file, and a
// folder that can be opened and flushed.
static int database(void) {
    struct { long long start, length; int process; short type, whence; } lock = {0, 1, 0, 3, 0};
    unsigned long long one[18] = {0}, two[18] = {0};
    char a[] = "/tmp/dbaXXXXXX", b[] = "/tmp/dbbXXXXXX";
    int first = mkstemp(a), second = mkstemp(b);
    if (first < 0 || second < 0 || fcntl(first, 7, &lock) != 0 || lock.type != 2) return 0;
    // The file number is the second eight bytes of Darwin's struct stat.
    if (fstat(first, one) != 0 || fstat(second, two) != 0 || one[1] == 0 || one[1] == two[1]) return 0;
    int folder = open("/tmp", 0);
    int flushed = folder >= 0 && fsync(folder) == 0;
    close(folder);
    close(first);
    close(second);
    return flushed;
}

int main(void) {
    mkdir("/tonic-test", 0755);
    if (chdir("/tonic-test") != 0) return 1;
    char here[1024];
    if (getcwd(here, sizeof here) == 0 || strcmp(here, "/tonic-test") != 0) return 2;

    char name[] = "file-XXXXXX";
    int fd = mkstemp(name);
    if (fd < 0) return 3;
    char back[4] = {0};
    if (pwrite(fd, "abc", 3, 2) != 3 || pread(fd, back, 3, 2) != 3 || strcmp(back, "abc") != 0) return 4;
    close(fd);

    void* dir = opendir(".");
    if (dir == 0) return 5;
    int found = 0;
    for (Dirent* entry; (entry = readdir(dir)) != 0;)
        if (strcmp(entry->name, name) == 0) found = 1;
    closedir(dir);
    if (!found || unlink(name) != 0) return 6;

    if (strcmp(strndup("abcdef", 3), "abc") != 0) return 7;
    setenv("TONIC_TEST", "yes", 1);
    if (getenv("TONIC_TEST") == 0 || strcmp(getenv("TONIC_TEST"), "yes") != 0) return 8;

    Mutex mutex;
    Cond cond;
    pthread_mutex_init(&mutex, 0);
    pthread_cond_init(&cond, 0);
    pthread_mutex_lock(&mutex);
    Time wait = {0, 20000000};
    if (pthread_cond_timedwait_relative_np(&cond, &mutex, &wait) != 60) return 9;
    pthread_mutex_unlock(&mutex);

    unsigned word = 1;
    if (__ulock_wait(0x01000001, &word, 1, 20000) != -60) return 10;
    if (__ulock_wait(1, &word, 2, 0) != 0) return 11;
    int a = 0, b = 0, length = 0;
    long big = 0;
    char word2[16] = {0};
    double half = 0;
    if (sscanf("12 abc 5000000000 2.5 ff", "%d %15s %ld %lf %x%n", &a, word2, &big, &half, &b, &length) != 5) return 12;
    if (a != 12 || strcmp(word2, "abc") != 0 || big != 5000000000L || half != 2.5 || b != 255 || length != 24) return 13;

    int wide = 0;
    if (mbrtowc_l(&wide, "\xc3\xa9", 2, 0, 0) != 2 || wide != 0xe9) return 14;
    const int digits[] = {'4', '2', 'x', 0};
    int* stopped = 0;
    if (wcstol(digits, &stopped, 10) != 42 || *stopped != 'x') return 15;

    unsigned semaphore = 0;
    semaphore_create(mach_task_self_, &semaphore, 0, 0);
    semaphore_signal(semaphore);
    if (semaphore_wait(semaphore) != 0) return 16;
    if (__divti3((__int128)1 << 70, 1 << 10) != (__int128)1 << 60) return 17;
    if (!handshake()) return 18;
    if (!paths()) return 19;
    if (!mapped()) return 20;
    if (!disk()) return 21;
    if (!database()) return 22;
    return 100;
}
