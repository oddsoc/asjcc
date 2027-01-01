/* Atomic functions for objects which aren't _Atomic. Returns the number of the
 * failed check. */
#define ORDER __ATOMIC_SEQ_CST

int calls;
int *next(int *p) {
    calls++;
    return p;
}

int main(void) {
    int n = 10;
    if (__atomic_fetch_add(&n, 5, ORDER) != 10 || n != 15) return 1;
    if (__atomic_add_fetch(&n, 5, ORDER) != 20 || n != 20) return 2;
    if (__atomic_fetch_sub(&n, 1, ORDER) != 20 || n != 19) return 3;
    if (__atomic_sub_fetch(&n, 1, ORDER) != 18 || n != 18) return 4;
    if (__atomic_fetch_and(&n, 3, ORDER) != 18 || n != 2) return 5;
    if (__atomic_or_fetch(&n, 5, ORDER) != 7 || n != 7) return 6;
    if (__atomic_fetch_or(&n, 8, ORDER) != 7 || n != 15) return 7;
    if (__atomic_and_fetch(&n, 6, ORDER) != 6 || n != 6) return 8;
    if (__atomic_xor_fetch(&n, 3, ORDER) != 5 || n != 5) return 9;
    if (__atomic_fetch_xor(&n, 1, ORDER) != 5 || n != 4) return 10;
    if (__atomic_exchange_n(&n, 9, ORDER) != 4 || n != 9) return 11;

    /* the result wraps in the type of the object */
    unsigned char small = 250;
    if (__atomic_add_fetch(&small, 10, ORDER) != 4 || small != 4) return 12;
    signed char negative = -128;
    if (__atomic_sub_fetch(&negative, 1, ORDER) != 127) return 13;
    long big = 1L << 40;
    if (__atomic_add_fetch(&big, -1, __ATOMIC_RELAXED) != (1L << 40) - 1) return 14;
    if (sizeof(__atomic_add_fetch(&small, 1, ORDER)) != 1 || small != 4) return 15;

    int expected = 1;
    if (__atomic_compare_exchange_n(&n, &expected, 2, 0, ORDER, ORDER)) return 16;
    if (expected != 9 || n != 9) return 17;
    if (!__atomic_compare_exchange_n(&n, &expected, 2, 0, ORDER, ORDER)) return 18;
    if (expected != 9 || n != 2) return 19;

    int *p = &n, *old = __atomic_exchange_n(&p, &expected, ORDER);
    if (old != &n || *p != 9) return 20;
    if (!__atomic_compare_exchange_n(&p, &old, 0, 1, ORDER, ORDER) != 1) return 21;
    if (old != &expected || *old != 9) return 22;
    if (!__atomic_compare_exchange_n(&p, &old, &n, 0, ORDER, ORDER)) return 23;
    if (*p != 2) return 24;

    if (__atomic_add_fetch(next(&n), 1, ORDER) != 3 || calls != 1) return 25;
    __atomic_thread_fence(ORDER);
    __atomic_signal_fence(ORDER);
    return 0;
}
