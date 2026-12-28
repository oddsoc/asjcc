/* Checks _Atomic objects of each size which processors can use in one go. Returns
   the line of the failed check. */
#include <stdatomic.h>
#include <stddef.h>

typedef _Atomic int counter;
_Atomic(int) by_type = 5;
counter by_name[3] = {1, 2, 3};
static _Atomic(int *) where;
struct small { char c[4]; };
struct pair { short a, b; };
struct mixed { char c; _Atomic long n; _Atomic struct pair pair; };

int calls;
counter *next(counter *p) {
    calls++;
    return p + 1;
}

_Atomic short returned(_Atomic short n) { return n += 1; }
int first(_Atomic int a[]) { return a[0]; }

#define CHECK_INT(type, big) do { \
    _Atomic type n = big; \
    type was; \
    if (n != (type)(big) || (n += 3) != (type)(big + 3)) return __LINE__; \
    if (n++ != (type)(big + 3) || ++n != (type)(big + 5)) return __LINE__; \
    if (n-- != (type)(big + 5) || --n != (type)(big + 3)) return __LINE__; \
    if ((n -= 3) != (type)(big) || (n ^= 5) != (type)(big ^ 5)) return __LINE__; \
    n = 100; \
    if ((n *= 1.5) != (type)150 || (n /= 7) != (type)((type)150 / 7)) return __LINE__; \
    n = 12; \
    if ((n <<= 2) != 48 || (n >>= 1) != 24 || (n %= 7) != 3) return __LINE__; \
    if ((n |= 12) != 15 || (n &= 6) != 6) return __LINE__; \
    if (atomic_exchange(&n, big) != 6) return __LINE__; \
    if (atomic_fetch_add(&n, 2) != (type)(big)) return __LINE__; \
    if (atomic_fetch_sub(&n, 3) != (type)(big + 2)) return __LINE__; \
    if (atomic_load(&n) != (type)(big - 1)) return __LINE__; \
    atomic_store(&n, 10); \
    if (atomic_fetch_or(&n, 5) != 10 || atomic_fetch_and(&n, 7) != 15) return __LINE__; \
    if (atomic_fetch_xor(&n, 2) != 7 || n != 5) return __LINE__; \
    n = big; \
    was = 1; \
    if (atomic_compare_exchange_strong(&n, &was, 9)) return __LINE__; \
    if (was != (type)(big) || n != (type)(big)) return __LINE__; \
    if (!atomic_compare_exchange_strong(&n, &was, 9)) return __LINE__; \
    if (n != 9 || was != (type)(big)) return __LINE__; \
} while (0)

int ints(void) {
    CHECK_INT(char, 125);
    CHECK_INT(signed char, -128);
    CHECK_INT(unsigned char, 254);
    CHECK_INT(short, 32767);
    CHECK_INT(unsigned short, 65535);
    CHECK_INT(int, -5);
    CHECK_INT(unsigned, 4294967290u);
    CHECK_INT(long, -5000000000);
    CHECK_INT(unsigned long, 18446744073709551000u);
    return 0;
}

/* Only the object can change, and not what's in the same word. */
int neighbours(void) {
    struct { _Atomic unsigned char a, b, c, d; _Atomic short e, f; } s =
        {1, 255, 3, 4, -1, 6};
    unsigned char b = 255;
    short e = -1;

    s.b++;
    if (s.a != 1 || s.b != 0 || s.c != 3 || s.d != 4) return __LINE__;
    if (atomic_exchange(&s.d, 200) != 4 || s.c != 3 || s.d != 200) return __LINE__;
    if (atomic_compare_exchange_strong(&s.c, &b, 7) || b != 3) return __LINE__;
    if (!atomic_compare_exchange_weak(&s.c, &b, 7) || s.c != 7) return __LINE__;
    if (!atomic_compare_exchange_strong(&s.e, &e, -9)) return __LINE__;
    if (s.e != -9 || s.f != 6 || s.d != 200) return __LINE__;
    s.f -= 8;
    if (s.f != -2 || s.e != -9) return __LINE__;
    return 0;
}

int others(void) {
    _Atomic _Bool b = 0;
    _Atomic float f = 1.5f;
    _Atomic double d = 0.1;
    float was = 2;

    b = 0.5;
    if (b != 1 || b++ != 1 || b != 1 || b-- != 1 || b != 0) return __LINE__;
    if ((b |= 4) != 1 || (b ^= 1) != 0) return __LINE__;
    if ((f *= 2) != 3 || f++ != 3 || f != 4 || --f != 3) return __LINE__;
    if (atomic_compare_exchange_strong(&f, &was, 5) || was != 3) return __LINE__;
    if (!atomic_compare_exchange_strong(&f, &was, 5) || f != 5) return __LINE__;
    if ((d += 0.2) != 0.1 + 0.2 || atomic_exchange(&d, 7) != 0.1 + 0.2) return __LINE__;
    if ((d /= 2) != 3.5 || (int)d != 3) return __LINE__;
    return 0;
}

int pointers(void) {
    int n[4] = {1, 2, 3, 4};
    int *was = n;

    where = n;
    if (*where++ != 1 || *where != 2 || *++where != 3) return __LINE__;
    if (*(where -= 2) != 1 || *(where += 3) != 4) return __LINE__;
    if (atomic_compare_exchange_strong(&where, &was, 0) || *was != 4) return __LINE__;
    if (*atomic_exchange(&where, n) != 4 || where != n) return __LINE__;
    if (atomic_fetch_add(&where, 2) != n || where != n + 2) return __LINE__;
    if (atomic_fetch_sub(&where, 1) != n + 2 || *where != 2) return __LINE__;
    where = NULL;
    if (where || atomic_load(&where)) return __LINE__;
    return 0;
}

int structs(void) {
    _Atomic struct small small = {{1, 2, 3, 4}};
    struct small copy = small, new = {{5, 6, 7, 8}};
    struct mixed mixed = {1, 2, {3, 4}}, *p = &mixed;
    struct pair pair = p->pair;

    if (copy.c[0] != 1 || copy.c[3] != 4 || pair.a != 3 || pair.b != 4) return __LINE__;
    if (!atomic_compare_exchange_strong(&small, &copy, new)) return __LINE__;
    copy = small;
    if (copy.c[0] != 5 || copy.c[3] != 8) return __LINE__;
    pair.b = 9;
    if (atomic_exchange(&p->pair, pair).b != 4) return __LINE__;
    pair = (p->pair = pair);
    if (pair.a != 3 || atomic_load(&p->pair).b != 9) return __LINE__;
    p->n += 40;
    if (mixed.n != 42 || mixed.c != 1) return __LINE__;
    if (_Alignof(_Atomic struct small) != 4 || _Alignof(struct small) != 1) return __LINE__;
    if (sizeof(_Atomic struct small) != 4 || offsetof(struct mixed, n) != 8) return __LINE__;
    return 0;
}

/* The object and the value are only worked out once, and the result of using an
   atomic object isn't one. */
int expressions(void) {
    memory_order order = memory_order_relaxed;
    register _Atomic int r = 4;
    volatile const _Atomic int c = 6;
    _Atomic int *literal = &(_Atomic int){7};
    void *any = literal;
    int n;

    *next(by_name) += 5;
    if (calls != 1 || by_name[1] != 7) return __LINE__;
    (*next(by_name))++;
    if (calls != 2 || by_name[1] != 8) return __LINE__;
    if (atomic_fetch_add_explicit(next(by_name), 3, order) != 8) return __LINE__;
    if (calls != 3 || by_name[1] != 11) return __LINE__;
    if ((r = by_type = 8) != 8 || by_type != 8 || (by_type, r) != 8) return __LINE__;
    if (c + *literal != 13 || (c ? r : c) != 8 || !any) return __LINE__;
    if (returned(40) != 41 || first(by_name) != 1) return __LINE__;
    n = _Generic(by_type, int: 1, default: 2) + _Generic(&by_type,
        int *: 10, _Atomic int *: 20) + _Generic((_Atomic long)1, long: 100);
    if (n != 121) return __LINE__;
    switch (by_type) { case 8: break; default: return __LINE__; }
    n = 0;
    for (r = 0; r < 5; r++) n += r;
    if (n != 10 || -r != -5 || !r || ~r != -6) return __LINE__;
    return 0;
}

int functions(void) {
    static atomic_flag flag = ATOMIC_FLAG_INIT;
    atomic_int n = ATOMIC_VAR_INIT(1);

    atomic_init(&n, 2);
    if (atomic_flag_test_and_set(&flag)) return __LINE__;
    if (!atomic_flag_test_and_set_explicit(&flag, memory_order_acquire)) return __LINE__;
    atomic_flag_clear_explicit(&flag, memory_order_release);
    if (atomic_flag_test_and_set(&flag)) return __LINE__;
    atomic_flag_clear(&flag);
    atomic_thread_fence(memory_order_acquire);
    atomic_thread_fence(memory_order_release);
    atomic_thread_fence(memory_order_acq_rel);
    atomic_thread_fence(memory_order_seq_cst);
    atomic_signal_fence(memory_order_seq_cst);
    atomic_store_explicit(&n, 3, memory_order_release);
    if (atomic_load_explicit(&n, memory_order_acquire) != 3) return __LINE__;
    if (!atomic_is_lock_free(&n) || !atomic_is_lock_free(&where)) return __LINE__;
    if (kill_dependency(n) != 3) return __LINE__;
#if ATOMIC_INT_LOCK_FREE != 2 || ATOMIC_POINTER_LOCK_FREE != 2
    return __LINE__;
#endif
    return 0;
}

int main(void) {
    int failed = ints();
    if (!failed) failed = neighbours();
    if (!failed) failed = others();
    if (!failed) failed = pointers();
    if (!failed) failed = structs();
    if (!failed) failed = expressions();
    if (!failed) failed = functions();
    return failed;
}
