#include <stdlib.h>
#include <stdnoreturn.h>

static int failed = 1;

noreturn void stop(int code);
static inline _Noreturn void finish(void);
_Noreturn extern void never_defined(void);

/* It only has to be on one of the declarations. */
void later(void);
_Noreturn void later(void) { stop(failed); }

noreturn void stop(int code) { exit(code); }
static inline _Noreturn void finish(void) { later(); }

int main(void) {
    failed = 0;
    finish();
}
