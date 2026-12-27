/* Checks #include and the directives which go with it, using the directories in
 * PREPROCESSOR_FLAGS in scripts/test.sh. Returns the number of the failed check.
 */
#include <stdarg.h>
#include <stddef.h>
#include <stdio.h>
#include <string.h>

#include "include/guarded.h"
#include <guarded.h>
#include "include/once.h"
#include <once.h>

/* There are two of these, and the first includes the next. */
#include <layered.h>

#define NAME(file) <file.h>
#include NAME(repeated)
#include NAME(repeated)

#if !__has_include(<guarded.h>) || !__has_include("include/once.h") || \
    __has_include("guarded.h/none") || __has_include(<none.h>)
#error "__has_include is wrong"
#endif

static const unsigned char embedded[] = {
#embed "include/data.txt" limit(6) prefix(1, ) suffix(, 2)
};

static const char all[] = {
#embed "include/data.txt" suffix(, 0)
};

static const int empty[] = {
#embed "include/data.txt" limit(0) if_empty(7, 8, 9)
};

int main(void) {
    if (guarded != 1 || once != 2) return 1;
    if (LAYERS != 3) return 2;
    if (repeated_0 + repeated_1 != 1) return 3;

    if (sizeof embedded != 8 || embedded[0] != 1 || embedded[7] != 2) return 4;
    if (memcmp(embedded + 1, "Some \"", 6)) return 5;
    if (strcmp(all, "Some \"text\"\\\n")) return 6;
    if (sizeof empty / sizeof *empty != 3 || empty[2] != 9) return 7;

    if (__LINE__ != 48 || !strstr(__FILE__, "includes.c")) return 8;
#line 200 "renamed.c"
    if (__LINE__ != 200 || strcmp(__FILE__, "renamed.c")) return 9;
# 300 "again.c"
    if (__LINE__ != 300 || strcmp(__FILE__, "again.c")) return 10;
#line 5
    if (__LINE__ != 5 || strcmp(__FILE__, "again.c")) return 11;

    return 0;
}
