/* Checks atomic loads and stores. Returns the number of the failed check. */
#include <stddef.h>

struct counts { signed char small; unsigned char byte; int *where; long big; };
int calls;
int *next(int *p) {
    calls++;
    return p + 1;
}

int main(void) {
    int n[2] = {1, 2};
    if (__atomic_load_n(&n[1], __ATOMIC_RELAXED) != 2) return 1;
    __atomic_store_n(n, 5, __ATOMIC_RELAXED);
    if (n[0] != 5 || n[1] != 2) return 2;

    struct counts c = {-1, 0, n, 1L << 40}, *p = &c;
    __atomic_store_n(&p->byte, 300, __ATOMIC_RELEASE);
    if (__atomic_load_n(&p->byte, __ATOMIC_ACQUIRE) != 44) return 3;
    if (__atomic_load_n(&p->small, __ATOMIC_SEQ_CST) != -1) return 4;
    if (*__atomic_load_n(&p->where, __ATOMIC_ACQUIRE) != 5) return 5;
    if (__atomic_load_n(&c.big, 0) >> 40 != 1) return 6;
    if (offsetof(struct counts, byte) != 1 || sizeof __atomic_load_n(&p->small, 0) != 1) return 7;

    __atomic_store_n(next(n), 7, 0);
    if (n[1] != 7 || calls != 1) return 8;
    if (__atomic_load_n(next(n), 0) != 7 || calls != 2) return 9;
    return 0;
}
