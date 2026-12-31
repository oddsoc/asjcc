/* What hasn't changed since setjmp was called has to be the same when it returns again,
 * wherever it's kept. Returns the number of the failed check. */
#include <setjmp.h>

/* More than there are registers for. */
#define EACH(X) \
    X(0) X(1) X(2) X(3) X(4) X(5) X(6) X(7) X(8) X(9) X(10) X(11) X(12) \
    X(13) X(14) X(15) X(16) X(17) X(18) X(19)

#define SET(n) int a##n = same(n);
#define CHECK(n) if (a##n != n) return 0;

static jmp_buf env;
static volatile int zero;

static __attribute__((noinline)) int same(int x) {
    return x + zero;
}

static __attribute__((noinline)) int go_back(int x) {
    volatile int used[100];
    for (int i = 0; i < 100; i++)
        used[i] = x;
    longjmp(env, used[x]);
    return 0;
}

static __attribute__((noinline)) int changed_copies(void) {
    int total = 0;
    EACH(SET)
    if (setjmp(env) == 0) {
        int extra = same(100);
#define COPY(n) int b##n = a##n + extra;
#define CHANGE(n) b##n += same(n);
#define ADD(n) total += b##n;
        EACH(COPY)
        EACH(CHANGE)
        EACH(ADD)
        same(total);
        return go_back(1);
    }
    EACH(CHECK)
    return 1;
}

static __attribute__((noinline)) int loop_variables(void) {
    int total = 0;
    EACH(SET)
    if (setjmp(env) == 0) {
#define LOOP(n) for (int i = a##n; i < 25; i++) total += same(i);
        EACH(LOOP)
        same(total);
        return go_back(1);
    }
    EACH(CHECK)
    return 1;
}

/* go_back can't be jumped to, as this still needs its frame. */
static __attribute__((noinline)) int last_call(int a, int b, int c, int d) {
    if (setjmp(env) == 0)
        return go_back(a);
    return a + b + c + d;
}

static __attribute__((noinline)) int calls_last_call(void) {
    EACH(SET)
    if (last_call(1, 2, 3, 4) != 10)
        return 0;
    EACH(CHECK)
    return 1;
}

int main(void) {
    if (!changed_copies())
        return 1;
    if (!loop_variables())
        return 2;
    if (!calls_last_call())
        return 3;
    return 0;
}
