/* Checks functions declared inside others, with jumps around the declarations.
 * Returns the number of the failed check. */
int after_goto(int n) {
    if (n) goto out;
    int next(int);
    n = next(n);
out:
    return n;
}

int in_loop(int n) {
    for (;;) {
        extern int next(int), twice(int);
        if (n > 20) break;
        n = twice(next(n));
        if (n % 4) continue;
        n = next(n);
    }
    return n;
}

int in_switch(int n) {
    switch (n) {
    case 1: {
        int next(int);
        n = next(5);
        break;
    }
    default: n = 0;
    }
    return n;
}

int next(int n) { return n + 1; }
int twice(int n) { return n * 2; }

int main(void) {
    if (after_goto(0) != 1 || after_goto(5) != 5) return 1;
    if (in_loop(0) != 30) return 2;
    if (in_switch(1) != 6 || in_switch(2) != 0) return 3;
    return 0;
}
