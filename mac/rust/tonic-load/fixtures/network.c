// SPDX-License-Identifier: GPL-3.0-or-later
// Mac test program for sockets. Returns 100, or the first failing check.

typedef struct {
    unsigned char length, family;
    unsigned short port;
    unsigned address;
    char zero[8];
} SockAddr;
typedef struct {
    int fd;
    short events, revents;
} PollFd;
typedef struct AddrInfo {
    int flags, family, kind, protocol;
    unsigned length;
    char* name;
    SockAddr* address;
    struct AddrInfo* next;
} AddrInfo;

extern int socket(int family, int kind, int protocol);
extern int bind(int fd, const SockAddr* address, unsigned length);
extern int listen(int fd, int backlog);
extern int connect(int fd, const SockAddr* address, unsigned length);
extern int accept(int fd, SockAddr* address, unsigned* length);
extern int getsockname(int fd, SockAddr* address, unsigned* length);
extern long send(int fd, const void* from, unsigned long n, int flags);
extern long recv(int fd, void* to, unsigned long n, int flags);
extern long write(int fd, const void* from, unsigned long n);
extern long read(int fd, void* to, unsigned long n);
extern int close(int fd);
extern int poll(PollFd* list, unsigned count, int milliseconds);
extern int fcntl(int fd, int command, ...);
extern int socketpair(int family, int kind, int protocol, int fds[2]);
extern int getaddrinfo(const char* node, const char* service, const AddrInfo* hints, AddrInfo** out);
extern void freeaddrinfo(AddrInfo* list);
extern int* __error(void);
extern int strcmp(const char* a, const char* b);

typedef struct {
    unsigned long long ident;
    short filter;
    unsigned short flags;
    unsigned fflags;
    long long data;
    void* udata;
} Event;
typedef struct {
    long long seconds, nanoseconds;
} Time;
extern int kqueue(void);
extern int kevent(int kq, const Event* changes, int n, Event* events, int room, const Time* timeout);
extern int pthread_create(void** thread, const void* attributes, void* (*start)(void*), void* argument);
extern int pthread_join(void* thread, void** result);

static void* trigger(void* queue) {
    Event event = {7, -10 /* EVFILT_USER */, 0, 0x01000000 /* NOTE_TRIGGER */, 0, 0};
    kevent((int)(long)queue, &event, 1, 0, 0, 0);
    return 0;
}

// The event loop as a Rust network library drives it: edge-triggered reads and
// writes, a user event from another thread, and a timer.
static int events(int reader, int writer) {
    char text[16];
    Event out[4], change[2] = {{(unsigned long long)reader, -1, 0x1 | 0x20 | 0x40, 0, 0, (void*)11},
                               {7, -10, 0x1 | 0x20 | 0x40, 0, 0, (void*)12}};
    Time none = {0, 0}, long_enough = {5, 0};
    int queue = kqueue();
    if (queue < 0 || fcntl(reader, 4, 4) != 0) return 20;
    if (kevent(queue, change, 2, out, 4, 0) != 2 || out[0].data != 0 || out[1].data != 0) return 21;
    if (kevent(queue, 0, 0, out, 4, &none) != 0) return 22;
    if (send(writer, "a", 1, 0) != 1) return 23;
    if (kevent(queue, 0, 0, out, 4, &long_enough) != 1 || out[0].udata != (void*)11 || out[0].data != 1) return 24;
    // Reported once, until the program reads.
    if (kevent(queue, 0, 0, out, 4, &none) != 0) return 25;
    if (read(reader, text, sizeof text) != 1 || read(reader, text, sizeof text) != -1) return 26;
    if (kevent(queue, 0, 0, out, 4, &none) != 0) return 27;
    if (send(writer, "b", 1, 0) != 1) return 28;
    if (kevent(queue, 0, 0, out, 4, &long_enough) != 1 || read(reader, text, sizeof text) != 1) return 29;
    int second = fcntl(queue, 67 /* F_DUPFD_CLOEXEC */, 3);
    if (second < 3 || second == queue) return 30;
    void* thread;
    if (pthread_create(&thread, 0, trigger, (void*)(long)queue) != 0) return 31;
    if (kevent(second, 0, 0, out, 4, &long_enough) != 1 || out[0].udata != (void*)12) return 32;
    pthread_join(thread, 0);
    Event timer = {1, -7 /* EVFILT_TIMER */, 0x1 | 0x10, 0, 20, (void*)13};
    if (kevent(queue, &timer, 1, out, 4, &long_enough) != 1 || out[0].udata != (void*)13) return 33;
    Event room = {(unsigned long long)writer, -2, 0x1 | 0x20, 0, 0, (void*)14};
    if (kevent(queue, &room, 1, out, 4, &long_enough) != 1 || out[0].udata != (void*)14) return 34;
    close(second);
    close(queue);
    return 0;
}

int main(void) {
    int server = socket(2, 1, 0);
    SockAddr address = {16, 2, 0, 0x0100007f, {0}};
    unsigned length = sizeof address;
    if (server < 0 || bind(server, &address, length) != 0 || listen(server, 1) != 0) return 1;
    if (getsockname(server, &address, &length) != 0 || address.family != 2 || address.port == 0) return 2;

    int client = socket(2, 1, 0);
    if (connect(client, &address, sizeof address) != 0) return 3;
    int peer = accept(server, 0, 0);
    if (peer < 0) return 4;

    char text[16] = {0};
    if (fcntl(peer, 4 /* F_SETFL */, 4 /* O_NONBLOCK */) != 0 || !(fcntl(peer, 3) & 4)) return 5;
    if (recv(peer, text, sizeof text, 0) != -1 || *__error() != 35) return 6;
    if (send(client, "ping", 5, 0) != 5) return 7;
    PollFd ready = {peer, 1, 0};
    if (poll(&ready, 1, 2000) != 1 || !(ready.revents & 1)) return 8;
    if (read(peer, text, sizeof text) != 5 || strcmp(text, "ping") != 0) return 9;
    int failed = events(peer, client);
    if (failed) return failed;
    close(client);
    close(peer);
    close(server);

    int pair[2];
    if (socketpair(1, 1, 0, pair) != 0) return 10;
    if (write(pair[0], "x", 1) != 1 || read(pair[1], text, 1) != 1 || text[0] != 'x') return 11;

    AddrInfo hints = {0};
    hints.family = 2;
    hints.kind = 1;
    AddrInfo* found = 0;
    if (getaddrinfo("localhost", "80", &hints, &found) != 0 || found == 0) return 12;
    if (found->address->family != 2 || found->address->port != 0x5000) return 13;
    freeaddrinfo(found);
    return 100;
}
