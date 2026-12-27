/* Checks labels before declarations and at the end of a block. Returns the
 * number of the failed check. */
typedef int number;

int before_declaration(int n) {
    int total = 0;
again:
    int step = n;
    total += step;
    if (--n) goto again;
    return total;
}

int before_type_name(int n) {
    goto here;
    n = 0;
here:
    number doubled = n * 2;
    return doubled;
}

int named_like_type(int n) {
    if (n) goto number;
    return 1;
number:
    number x = 2;
    return x;
}

int several(int n) {
    goto two;
one:
two:
three: __attribute__((unused));
four:
    static int calls = 10;
    if (n-- > 1) goto one;
    if (n == 0) goto three;
    return calls++;
}

void at_end(int *n) {
    if (*n > 5) goto end;
    *n = 5;
end:
}

int in_switch(int n) {
    int result = 0;
    switch (n) {
    case 1:
        int x = 10;
        result = x;
        break;
    case 2:
    case 3:
        enum { FIVE = 5 };
        struct pair { int a, b; } pair = {n, FIVE};
        result = pair.a * pair.b;
        break;
    case 4: {
        result = 40;
    inner:
    }
    case 5:
        extern int elsewhere(int);
        result = elsewhere(result);
        break;
    case 6:
        for (;;) {
            if (result++ == 3) break;
            continue;
        last:
        }
        break;
    default:
    }
    return result;
}

int elsewhere(int n) { return n + 1; }

int last_case(int n) {
    switch (n) { default: n = 7; break; case 1: }
    switch (n) case 7: lonely: n++;
    return n;
}

int nested(int n) {
    if (n) { goto out; }
    else {
        n = 3;
    unused:
        int n = 4;
        return n;
    out:
    }
    do { n++; next: } while (n < 10);
    return n;
}

int main(void) {
    int n = 9, m = 1;
    if (before_declaration(4) != 10 || before_type_name(6) != 12) return 1;
    if (named_like_type(0) != 1 || named_like_type(1) != 2) return 2;
    if (several(3) != 10 || several(9) != 11) return 3;
    at_end(&n);
    at_end(&m);
    if (n != 9 || m != 5) return 4;
    if (in_switch(1) != 10 || in_switch(2) != 10 || in_switch(3) != 15) return 5;
    if (in_switch(4) != 41 || in_switch(5) != 1 || in_switch(6) != 4) return 6;
    if (in_switch(7) != 0 || last_case(1) != 1 || last_case(2) != 8) return 7;
    if (nested(0) != 4 || nested(1) != 10) return 8;
    return 0;
}
