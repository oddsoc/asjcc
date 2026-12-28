/* Uses atomic objects from several threads, including those which are too large for
   the processor to use in one go. Returns the number of the failed check. */
#include <pthread.h>
#include <sched.h>
#include <stdatomic.h>
#include <string.h>

enum { THREADS = 4, TIMES = 20000 };

struct large { long a, b, c; };

static atomic_int n;
static _Atomic unsigned char bytes[4];
static _Atomic short product = 1;
static _Atomic double sum;
static _Atomic long double long_sum;
static _Atomic struct large large;
static _Atomic(char *) end;
static char text[1];
static atomic_flag lock = ATOMIC_FLAG_INIT;
static int locked;
static atomic_int nr_torn;

static void *work(void *arg) {
    int id = *(int *)arg;
    for (int i = 0; i < TIMES; i++) {
        n++;
        bytes[id]++;
        bytes[(id + 1) % 4] += 2;
        product *= 3;
        sum += 0.5;
        long_sum += 0.25;
        end++;

        struct large old = large, new;
        if (old.b != old.a * 2 || old.c != old.a * 3) nr_torn++;
        do {
            new = (struct large){old.a + 1, old.b + 2, old.c + 3};
        } while (!atomic_compare_exchange_weak(&large, &old, new));

        while (atomic_flag_test_and_set_explicit(&lock, memory_order_acquire))
            sched_yield();
        locked++;
        atomic_flag_clear_explicit(&lock, memory_order_release);
    }
    return 0;
}

/* Each side can only miss what the other wrote if they're reordered. */
static atomic_int x, y, start, saw_x, saw_y;
static void *one_side(void *arg) {
    (void)arg;
    for (int i = 1; i <= TIMES; i++) {
        while (start != i) sched_yield();
        y = i;
        saw_x = x == i;
        start = -i;
    }
    return 0;
}

static int message;
static atomic_int is_ready;
static void *send(void *arg) {
    (void)arg;
    message = 42;
    atomic_store_explicit(&is_ready, 1, memory_order_release);
    return 0;
}

int main(void) {
    pthread_t threads[THREADS];
    int ids[THREADS];
    short expected = 1;

    end = text;
    for (int i = 0; i < THREADS; i++) {
        ids[i] = i;
        if (pthread_create(&threads[i], 0, work, &ids[i])) return 1;
    }
    for (int i = 0; i < THREADS; i++) pthread_join(threads[i], 0);
    for (int i = 0; i < THREADS * TIMES; i++) expected *= 3;

    if (n != THREADS * TIMES || locked != n) return 2;
    for (int i = 0; i < 4; i++)
        if (bytes[i] != (unsigned char)(TIMES * 3)) return 3;
    if (product != expected) return 4;
    if (sum != n * 0.5 || long_sum != n * 0.25L) return 5;
    if (end - text != n) return 6;
    struct large result = atomic_load(&large);
    if (nr_torn || result.a != n || result.c != n * 3L) return 7;
    if (atomic_is_lock_free(&large) || (long_sum = 3) != 3 || long_sum-- != 3) return 8;
    if (atomic_exchange(&long_sum, 9) != 2 || (int)long_sum != 9) return 9;

    pthread_create(&threads[0], 0, one_side, 0);
    for (int i = 1; i <= TIMES; i++) {
        start = i;
        x = i;
        saw_y = y == i;
        while (start != -i) sched_yield();
        if (!saw_x && !saw_y) return 10;
    }
    pthread_join(threads[0], 0);

    message = 0;
    pthread_create(&threads[0], 0, send, 0);
    while (!atomic_load_explicit(&is_ready, memory_order_acquire)) sched_yield();
    if (message != 42) return 11;
    pthread_join(threads[0], 0);
    return 0;
}
