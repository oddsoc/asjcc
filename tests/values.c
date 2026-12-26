/* Checks variables which are set in more than one place. Returns the number of
   the failed check. */

int swaps(int n) {
    int a = 1, b = 2, c = 3;
    while (n--) {
        int old = a;
        a = b;
        b = c;
        c = old;
    }
    return a * 100 + b * 10 + c;
}

/* The loop is where the function starts. */
int changes_params(int n, int total) {
again:
    total += n;
    n--;
    if (n) goto again;
    return total;
}

int before_last_change(int n) {
    int i = 0, last;
    do {
        last = i;
        i += 3;
    } while (i < n);
    return last * 100 + i;
}

/* This is only set on the way to where it's used. */
int sometimes_set(int n) {
    int value, found = 0;
    for (int i = 0; i < n; i++) {
        if (i == 3) {
            value = i * 7;
            found = 1;
        }
        if (found && i == 5) return value;
    }
    return -1;
}

int jumps_into_loop(int n) {
    int i = 10, total = 0;
    if (n > 5) goto inside;
    for (i = 0; i < n; i++) {
        total += 100;
    inside:
        total += i;
    }
    return total;
}

int cases(int n) {
    int result = 1, extra = 0;
    switch (n) {
    case 0:
    case 1: extra = 5;
    case 2: result += 10;
    case 3: break;
    case 4: result = 7; break;
    default: result = extra;
    }
    return result + extra;
}

int nested(int n) {
    int total = 0, step = 1;
    for (int i = 0; i < n; i++) {
        for (int j = i; j; j--) {
            if (j == 3) continue;
            if (j == 7) break;
            total += step;
            step = i > j ? step + 1 : 1;
        }
        total = total > 1000 ? total - 1000 : total;
    }
    return total * 10 + step;
}

double floats(int n) {
    double x = 0, y = 1;
    float half = 0.5f;
    while (n-- > 0) {
        double next = x + y;
        x = y;
        y = next;
        if (n % 2) half *= 2;
    }
    return y + half;
}

/* One of these has to be in memory. */
int pointers(int n) {
    int a = n, b = n, *p = &a;
    while (b > 0) {
        *p += 2;
        b -= 1;
        if (a > 12) a -= 5;
    }
    return a * 10 + b;
}

int unreachable(int n) {
    int x = n;
    return x;
    while (x) x--;
unused:
    x = 5;
    goto unused;
}

/* There are more values than registers. */
long many(long n) {
    long a = 1, b = 2, c = 3, d = 4, e = 5, f = 6, g = 7, h = 8;
    long i = 9, j = 10, k = 11, l = 12, m = 13, o = 14, p = 15, q = 16;
    while (n--) {
        long old = a;
        a = b; b = c; c = d; d = e; e = f; f = g; g = h; h = i;
        i = j; j = k; k = l; l = m; m = o; o = p; p = q; q = old;
        if (n == 2) a = -a;
    }
    return a + b * 2 + c * 3 + d * 4 + e * 5 + f * 6 + g * 7 + h * 8
        + i * 9 + j * 10 + k * 11 + l * 12 + m * 13 + o * 14 + p * 15 + q * 16;
}

int never_loops(void) {
    int i = 0;
    for (i = 10; 0; i = 3) ;
    return i;
}

/* It's always the same constant, but it's set again in the loop. */
int same_constant(int n) {
    int x = 100, total = 0;
    while (n--) {
        for (int i = 0; i < 2; i++) total += x;
        x = 100;
    }
    return total + x;
}

/* Nothing uses the address, so this doesn't have to stay in memory. */
int unused_address(int n) {
    int x = 1, *p = &x;
    while (n--) {
        if (0) *p = 5;
        x += x;
    }
    return x;
}

/* The old value is still needed once the new one has been set. */
int old_and_new(int n) {
    int i = 0, total = 0, old;
    do {
        old = i;
        i = old + 2;
        total = i * 10 - total - old;
    } while (old < n);
    return total * 100 + old * 10 + i;
}

static int count, total;

/* Going round the loop is the only way for there to be an old value. */
int only_set_by_loop(void) {
    int old;
    do {
        int new = ++count;
        if (new > 1)
            total = total * 10 + old;
        old = new;
    } while (count < 4);
    return total;
}

int main(void) {
    if (swaps(0) != 123) return 1;
    if (swaps(1) != 231) return 2;
    if (swaps(5) != 312) return 3;
    if (changes_params(4, 100) != 110) return 4;
    if (before_last_change(10) != 912) return 5;
    if (before_last_change(0) != 3) return 6;
    if (sometimes_set(9) != 21) return 7;
    if (sometimes_set(4) != -1) return 8;
    if (jumps_into_loop(3) != 303) return 9;
    if (jumps_into_loop(12) != 121) return 10;
    if (cases(0) != 16) return 11;
    if (cases(2) != 11) return 12;
    if (cases(3) != 1) return 13;
    if (cases(4) != 7) return 14;
    if (cases(9) != 0) return 15;
    if (nested(12) != 594) return 16;
    if (floats(6) != 17) return 17;
    if (pointers(4) != 120) return 18;
    if (unreachable(6) != 6) return 19;
    if (many(0) != 1496) return 20;
    if (many(5) != 936) return 21;
    if (never_loops() != 10) return 22;
    if (same_constant(3) != 700) return 23;
    if (unused_address(6) != 64) return 24;
    if (old_and_new(5) != 3668) return 25;
    if (only_set_by_loop() != 123) return 26;
    return 0;
}
