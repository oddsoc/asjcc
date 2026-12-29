/* Functions which have nothing on the stack don't need rbp, but still have to keep
 * the stack aligned for what they call. Returns the number of the failed check. */
#include <stdint.h>

__attribute__((noinline)) int is_aligned(void) {
    _Alignas(16) char buffer[16];
    buffer[0] = 0;
    return ((uintptr_t)buffer & 15) == 0 && buffer[0] == 0;
}

/* These keep different numbers of values in registers across the call, which have
 * to be saved. */
__attribute__((noinline)) int none(void) {
    return is_aligned();
}

__attribute__((noinline)) int one(int a) {
    int ok = is_aligned();
    return ok && a == 1;
}

__attribute__((noinline)) int two(int a, int b) {
    int ok = is_aligned();
    return ok && a == 1 && b == 2;
}

__attribute__((noinline)) int three(int a, int b, int c) {
    int ok = is_aligned();
    return ok && a == 1 && b == 2 && c == 3;
}

__attribute__((noinline)) int four(int a, int b, int c, int d) {
    int ok = is_aligned();
    return ok && a == 1 && b == 2 && c == 3 && d == 4;
}

/* The last two arguments are on the stack, so these are found from rbp. */
__attribute__((noinline)) int many(int a, int b, int c, int d, int e, int f,
                                   int g, int h) {
    return is_aligned() && a + b + c + d + e + f == 21 && g == 7 && h == 8;
}

/* Returns early without calling anything. */
__attribute__((noinline)) int leaf_or_call(int n) {
    if (n < 0)
        return n;
    return is_aligned() + n;
}

int main(void) {
    if (!is_aligned())
        return 1;
    if (!none())
        return 2;
    if (!one(1))
        return 3;
    if (!two(1, 2))
        return 4;
    if (!three(1, 2, 3))
        return 5;
    if (!four(1, 2, 3, 4))
        return 6;
    if (!many(1, 2, 3, 4, 5, 6, 7, 8))
        return 7;
    if (leaf_or_call(-5) != -5 || leaf_or_call(2) != 3)
        return 8;
    return 0;
}
