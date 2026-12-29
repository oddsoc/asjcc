/* Calls to functions which don't return are guessed never to happen, so the code
 * which makes them is moved to the end. Returns the number of the failed check. */
#include <setjmp.h>
#include <stdlib.h>

static jmp_buf env;

int checked_divide(int a, int b) {
    if (b == 0)
        longjmp(env, 1);
    return a / b;
}

int total(const int *values, int n) {
    int sum = 0;
    for (int i = 0; i < n; i++) {
        if (values[i] == -1)
            abort();
        sum += checked_divide(100, values[i]);
    }
    return sum;
}

int main(void) {
    int values[] = {1, 2, 4, 5};
    int with_zero[] = {1, 0};

    if (setjmp(env) == 0) {
        if (total(values, 4) != 195)
            return 1;
        total(with_zero, 2);
        return 2;
    }
    if (total(values, 1) != 100)
        exit(3);
    return 0;
}
