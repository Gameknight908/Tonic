// SPDX-License-Identifier: GPL-3.0-or-later
// Mac test program for threads: a __thread variable (reached through the
// loader's thunk), the inline %gs:0 read libmimalloc uses for its thread id,
// and the pthread calls Roblox makes while starting.

typedef struct {
    long signature;
    char opaque[56];
} mutex_t;

extern void* pthread_self(void);
extern int pthread_create(void** thread, const void* attr, void* (*start)(void*), void* argument);
extern int pthread_join(void* thread, void** result);
extern int pthread_mutex_lock(mutex_t* mutex);
extern int pthread_mutex_unlock(mutex_t* mutex);
extern int pthread_once(long (*control)[2], void (*function)(void));

static mutex_t lock = {0x32AAABA7, {0}};
static long once[2] = {0x30B1BCBA, 0};
static int shared, once_runs;
__thread int counter = 5;

__attribute__((noinline)) static void bump(void) { ++counter; }
static void count_once(void) { ++once_runs; }

static int same_thread(void) {
    void* id;
    __asm__("movq %%gs:0, %0" : "=r"(id));
    return id == pthread_self();
}

static void* work(void* argument) {
    pthread_once(&once, count_once);
    for (int i = 0; i < 1000; ++i) {
        pthread_mutex_lock(&lock);
        ++shared;
        pthread_mutex_unlock(&lock);
        bump();
    }
    /* Each thread has its own counter and its own id. */
    return (counter == 1005 && same_thread()) ? argument : 0;
}

int main(void) {
    void* threads[4];
    long good = 0;
    for (long i = 0; i < 4; ++i)
        if (pthread_create(&threads[i], 0, work, (void*)(i + 1))) return 1;
    for (int i = 0; i < 4; ++i) {
        void* result = 0;
        pthread_join(threads[i], &result);
        good += (long)result;
    }
    return good == 10 && shared == 4000 && once_runs == 1 && counter == 5 && same_thread() ? 7042 : 2;
}
