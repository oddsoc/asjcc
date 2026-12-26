/* Checks _Thread_local. Returns the number of the failed check. */
#include <pthread.h>
#include <stddef.h>
#include <threads.h>

struct point { int x; double y; char name[6]; };

_Thread_local int number = 5;
static _Thread_local long zeros[4];
thread_local struct point point = {1, 2.5, "abc"};
_Alignas(64) _Thread_local char aligned = 'x';
_Thread_local long double wide = 1.5L;
static __thread int (*call)(int);
extern _Thread_local int later;
extern _Thread_local int other;
int shared = 1;

int twice(int n) { return n * 2; }
int next_other(void);
int *address_of_other(void);

int count(void) {
    static _Thread_local int calls = 10;
    return ++calls;
}

int use_later(void) { return later++; }
_Thread_local int later = 40;

/* Each thread starts from the initial values, and keeps its own. */
int check(int seed) {
    if (number != 5 || zeros[2] || point.y != 2.5 || wide != 1.5L) return 1;
    if (point.name[2] != 'c' || aligned != 'x' || call) return 2;
    if ((unsigned long)&aligned % 64) return 3;
    if (count() != 11 || count() != 12) return 4;
    if (use_later() != 40 || later != 41) return 5;
    if (next_other() != 101 || other != 101) return 6;
    if (&other != address_of_other()) return 7;

    number += seed;
    call = twice;
    if (call(number) != 2 * (5 + seed)) return 8;
    for (int i = 0; i < 4; i++) zeros[i] = i * seed;
    if (zeros[3] != 3 * seed || zeros[seed % 4] != seed % 4 * seed) return 9;

    struct point *p = &point, copy;
    p->x = seed;
    point.y *= p->x;
    copy = point;
    if (copy.x != seed || copy.y != 2.5 * seed || copy.name[1] != 'b') return 10;
    wide += number;
    if (wide != 6.5L + seed) return 11;
    int *q = &number, last = *q;
    q[0]--;
    if (number != last - 1 || (number > seed ? number : 0) != seed + 4) return 12;
    extern _Thread_local int number;
    if (number != seed + 4) return 13;
    return 0;
}

int *addresses[3];
void *run(void *arg) {
    int seed = *(int *)arg, failed = check(seed);
    addresses[seed] = &number;
    shared += seed;
    return (void *)(long)failed;
}

int main(void) {
    int seeds[] = {0, 1, 2};
    void *first = run(seeds);
    if (first) return (int)(long)first;
    for (int i = 1; i < 3; i++) {
        pthread_t thread;
        void *failed;
        if (pthread_create(&thread, NULL, run, &seeds[i])) return 21;
        if (pthread_join(thread, &failed)) return 22;
        if (failed) return (int)(long)failed;
    }
    if (shared != 4 || number != 4 || addresses[0] != &number) return 23;
    if (addresses[1] == &number || later != 41) return 24;
    return 0;
}
