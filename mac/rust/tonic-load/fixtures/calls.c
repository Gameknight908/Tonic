// SPDX-License-Identifier: GPL-3.0-or-later
// Mac test program calling Windows functions supplied by glue.cc: integers and
// doubles mixed past what either convention passes in registers.

extern long test_mix(long a, double b, long c, double d, long e, long f, long g, double h, long i, long j, float k);
extern double test_sum(double a, double b, double c, double d, double e, double f, double g, double h, double i);
extern unsigned long test_length(const char* text);

extern int snprintf(char* to, unsigned long size, const char* format, ...);
extern int strcmp(const char* a, const char* b);

/* Enough arguments that both conventions' registers run out. */
static int formats(void) {
    char text[128];
    snprintf(text, sizeof text, "%d %s %.2f %lu %c %x %5.1f| %d %d %d", -7, "tonic", 2.5, 1234567890123UL, 'z', 255,
             3.75, 1, 2, 3);
    return strcmp(text, "-7 tonic 2.50 1234567890123 z ff   3.8| 1 2 3") == 0;
}

typedef struct FILE FILE;
extern FILE* fopen(const char* path, const char* mode);
extern unsigned long fwrite(const void* p, unsigned long size, unsigned long count, FILE* f);
extern unsigned long fread(void* p, unsigned long size, unsigned long count, FILE* f);
extern int fclose(FILE* f);
extern int fprintf(FILE* f, const char* format, ...);

/* A path from the Mac root, written and read back. */
static int files(void) {
    FILE* f = fopen("/tmp/tonic-test", "w");
    if (!f || fwrite("abc", 1, 3, f) != 3 || fprintf(f, "%d", 42) != 2 || fclose(f)) return 0;
    char back[8] = {0};
    f = fopen("/tmp/tonic-test", "r");
    if (!f || fread(back, 1, 7, f) != 5 || fclose(f)) return 0;
    return strcmp(back, "abc42") == 0;
}

typedef struct {
    double x, y, width, height;
} Rect;
typedef struct {
    long location, length;
} Range;
extern Rect test_grow(Rect r, Range by);

static int structures(void) {
    Rect r = {1, 2, 3, 4};
    Range by = {10, 20};
    Rect g = test_grow(r, by);
    return g.x == 1 && g.y == 2 && g.width == 13 && g.height == 24;
}

int main(void) {
    long mixed = test_mix(1, 2.0, 3, 4.0, 5, 6, 7, 8.0, 9, 10, 11.0f);
    double sum = test_sum(1, 2, 3, 4, 5, 6, 7, 8, 9);
    /* Each argument is weighted by its position, so a misplaced one shows. */
    return mixed == 506 && sum == 285.0 && test_length("tonic") == 5 && formats() && files() && structures() ? 7 : 1;
}
