// Test object for the arm64 loader. No Roblox or Android code.
extern int host_add(int, int);
extern void host_log(const char *);
extern long host_value;
__attribute__((weak)) extern void host_missing(void);

static int a = 1, b = 2, c = 3, d = 4;
int *const table[] = {&a, &b, &c, &d};      // RELATIVE, read-only after relocation
int *mutable_table[70] = {[0] = &a, [1] = &b, [69] = &d}; // RELATIVE, sparse for RELR
long *value_ptr = &host_value;              // ABS64
int (*add_ptr)(int, int) = host_add;        // ABS64
int exported = 42;
int *exported_ptr = &exported;              // ABS64 against own symbol
char zeroed[20000];                         // .bss across pages

int twice(int x) { return x * 2; }
int call(int x) {
    host_log("call");
    if (host_missing) host_missing();
    return twice(x) + (int)host_value;      // JUMP_SLOT, GLOB_DAT
}
// Volatile, or the compiler runs the constructors itself at build time.
__attribute__((constructor)) static void ctor1(void) { *(volatile int *)&a = 10; }
__attribute__((constructor)) static void ctor2(void) { *(volatile int *)&b = 20; }
