/* Checks that the system headers can be used. Returns the number of the failed
 * check. */
#include <assert.h>
#include <ctype.h>
#include <errno.h>
#include <limits.h>
#include <math.h>
#include <pthread.h>
#include <stdarg.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <time.h>
#include <unistd.h>

struct item { int key; char name[12]; };
struct __attribute__((packed)) small { char a; int b; };

static int by_key(const void *a, const void *b) {
    return ((const struct item *)a)->key - ((const struct item *)b)->key;
}
static void *work(void *arg) {
    *(int *)arg *= 2;
    return arg;
}
static const char *name_of_this(void) { return __func__; }

int main(void) {
    struct item items[] = {{3, "three"}, {1, "one"}, {2, "two"}};
    qsort(items, 3, sizeof items[0], by_key);
    if (strcmp(items[0].name, "one") || items[2].key != 3) return 1;

    char text[64];
    int length = snprintf(text, sizeof text, "%s %.3f %ld %zu", "a", 1.41421,
                          LONG_MAX, sizeof(int64_t));
    if (strcmp(text, "a 1.414 9223372036854775807 8")) return 2;
    if (length != 29 || toupper(text[0]) != 'A' || !isdigit('5')) return 3;
    assert(length > 5);

    FILE *file = fopen("/nonexistent/file", "r");
    if (file || errno != ENOENT) return 4;
    if (putc('.', stdout) != '.' || fflush(stdout) || ferror(stdout)) return 5;
    struct stat info;
    if (stat("/", &info) || !S_ISDIR(info.st_mode)) return 6;

    pthread_t thread;
    int n = 21;
    void *result;
    if (pthread_create(&thread, NULL, work, &n)) return 7;
    if (pthread_join(thread, &result) || result != &n || n != 42) return 8;

    struct tm day = {0};
    day.tm_year = 100;
    day.tm_mday = 1;
    strftime(text, sizeof text, "%Y-%m-%d", &day);
    if (strcmp(text, "2000-01-01")) return 9;

    if (sizeof(max_align_t) != 32 || sizeof(struct small) != 5) return 10;
    if (strcmp(name_of_this(), "name_of_this")) return 11;
    if (sizeof __func__ != 5 || strcmp(__func__, "main")) return 12;
    return 0;
}
