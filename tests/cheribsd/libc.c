/* Uses CheriBSD's C library, which was compiled by clang. Returns the number of
   the failed check. */

#include <cheriintrin.h>
#include <ctype.h>
#include <errno.h>
#include <pthread.h>
#include <setjmp.h>
#include <signal.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>
#include <unistd.h>

struct pair { char *name; int n; };

static _Thread_local int per_thread = 5;
static volatile sig_atomic_t signalled;
static sigjmp_buf before;

static int by_name(const void *a, const void *b) {
    return strcmp(((const struct pair *)a)->name,
        ((const struct pair *)b)->name);
}

static int format(char *buf, size_t size, const char *how, ...) {
    va_list args, copy;
    va_start(args, how);
    va_copy(copy, args);
    int needed = vsnprintf(NULL, 0, how, copy);
    va_end(copy);
    int written = vsnprintf(buf, size, how, args);
    va_end(args);
    return needed == written ? written : -1;
}

static void *thread(void *arg) {
    per_thread += *(int *)arg;
    *(int *)arg = per_thread;
    return arg;
}

static void handler(int sig, siginfo_t *info, void *context) {
    signalled = info->si_code;
    siglongjmp(before, sig);
}

int main(int argc, char **argv) {
    char buf[200];

    /* Variadic calls, with more than there are registers for. */
    sprintf(buf, "%d %s %c %.3f %ld %x %5.1Lf %s", 1, "two", '3', 4.0, 5L, 6u,
        7.5L, "eight");
    if (strcmp(buf, "1 two 3 4.000 5 6   7.5 eight")) return 1;
    if (snprintf(buf, sizeof buf, "none") != 4) return 2;
    if (format(buf, sizeof buf, "%s=%d %g %jd", "x", -3, 0.5, INTMAX_MIN) != 29
        || strcmp(buf, "x=-3 0.5 -9223372036854775808"))
        return 3;
    int day, year, used;
    char month[10];
    if (sscanf("27 Dec 2026", "%d %9s %d%n", &day, month, &year, &used) != 3
        || day != 27 || strcmp(month, "Dec") || year != 2026 || used != 11)
        return 4;

    /* Memory from malloc is bounded too. */
    int *heap = malloc(5 * sizeof *heap);
    if (!cheri_is_valid(heap) || cheri_length_get(heap) < 20
        || cheri_length_get(heap) > 32)
        return 5;
    uintptr_t integer = (uintptr_t)heap;
    *(int *)(integer + 4) = 6;
    if (heap[1] != 6) return 6;
    heap = realloc(heap, 100000);
    if (heap[1] != 6 || !cheri_is_valid(heap)) return 7;
    free(heap);

    /* The library calls back, with what it copied. */
    struct pair pairs[] = {{"d", 4}, {"a", 1}, {"c", 3}, {"b", 2}};
    qsort(pairs, 4, sizeof *pairs, by_name);
    for (int i = 0; i < 4; i++)
        if (pairs[i].n != i + 1 || *pairs[i].name != 'a' + i) return 8;
    struct pair key = {"c"}, *found;
    found = bsearch(&key, pairs, 4, sizeof *pairs, by_name);
    if (found != pairs + 2) return 9;

    /* These use inline functions from its headers. */
    if (!isalpha('x') || isdigit('x') || toupper('x') != 'X') return 10;
    errno = 0;
    if (close(-1) != -1 || errno != EBADF) return 11;
    if (strtol("0x7fz", argv, 16) != 0x7f || **argv != 'z') return 12;

    int n = 3;
    void *result;
    pthread_t id;
    if (pthread_create(&id, NULL, thread, &n) || pthread_join(id, &result))
        return 13;
    if (result != &n || n != 8 || per_thread != 5) return 14;

    /* Going outside something can be handled. */
    struct sigaction action = {.sa_flags = SA_SIGINFO};
    action.sa_sigaction = handler;
    sigemptyset(&action.sa_mask);
    if (sigaction(SIGPROT, &action, NULL)) return 15;
    volatile int past = 4;
    switch (sigsetjmp(before, 1)) {
        case 0: return pairs[past].n ? 16 : 17;
        case SIGPROT: break;
        default: return 18;
    }
    if (signalled != PROT_CHERI_BOUNDS) return 19;

    if (!getenv("HOME") || argc != 1) return 20;
    return puts("done") < 0;
}
