/* Checks each way of finding a case. Returns the number of the failed check. */
#include <limits.h>

int dense(int n) {
    switch (n) {
    case 3: return 30;
    case 1: return 10;
    case 2: n++; /* fall through */
    case 4: return n * 100;
    case 7: return 70;
    case 8: break;
    default: return -1;
    case 5: return 50;
    }
    return 80;
}

int negative(int n) {
    switch (n) {
    case -3: return 1;
    case -2: return 2;
    case -1: return 3;
    case 0: return 4;
    case 1: return 5;
    }
    return 0;
}

int sparse(int n) {
    switch (n) {
    case INT_MIN: return 1;
    case -1000: return 2;
    case -1: return 3;
    case 0: return 4;
    case 500: return 5;
    case 70000: return 6;
    case INT_MAX: return 7;
    default: return 0;
    }
}

int mixed(unsigned n) {
    switch (n) {
    case 100: case 101: case 102: return 1;
    case 104: return 2;
    case 105: return 3;
    case 5: return 4;
    case 5000: return 5;
    case 0x7fffffff: return 6;
    case 0x80000000: return 7;
    case 0xfffffffb: return 8;
    case 0xfffffffc: return 9;
    case 0xfffffffd: return 10;
    case 0xfffffffe: return 11;
    case 0xffffffff: return 12;
    }
    return 0;
}

int wide(long n) {
    switch (n) {
    case 1L << 40: return 1;
    case (1L << 40) + 1: return 2;
    case (1L << 40) + 2: return 3;
    case (1L << 40) + 3: return 4;
    case (1L << 40) + 5: return 5;
    case LONG_MIN: return 6;
    case LONG_MAX: return 7;
    case 1: return 8;
    }
    return 0;
}

int reads;
volatile int source = 4;
int next(void) { reads++; return source; }

int duff(int n) {
    int count = 0;
    switch (n % 6) {
    case 0: do { count++;
    case 5: count++;
    case 4: count++;
    case 3: count++;
    case 2: count++;
    case 1: count++;
            } while ((n -= 6) > 0);
    }
    return count;
}

int main(void) {
    if (dense(0) != -1 || dense(1) != 10 || dense(2) != 300) return 1;
    if (dense(3) != 30 || dense(4) != 400 || dense(5) != 50) return 2;
    if (dense(6) != -1 || dense(7) != 70 || dense(8) != 80) return 3;
    if (dense(9) != -1 || dense(-1) != -1 || dense(INT_MIN) != -1) return 4;
    for (int i = -3; i < 2; i++)
        if (negative(i) != i + 4) return 5;
    if (negative(-4) || negative(2) || negative(INT_MAX)) return 6;
    if (sparse(INT_MIN) != 1 || sparse(-1000) != 2 || sparse(-1) != 3) return 7;
    if (sparse(0) != 4 || sparse(500) != 5 || sparse(70000) != 6) return 8;
    if (sparse(INT_MAX) != 7 || sparse(1) || sparse(-999)) return 9;
    if (mixed(101) != 1 || mixed(103) || mixed(104) != 2) return 10;
    if (mixed(105) != 3 || mixed(106) || mixed(99) || mixed(0)) return 11;
    if (mixed(5) != 4 || mixed(5000) != 5 || mixed(0x7fffffff) != 6) return 12;
    if (mixed(0x80000000) != 7 || mixed(-1) != 12 || mixed(-6)) return 13;
    if (wide(1L << 40) != 1 || wide((1L << 40) + 5) != 5) return 14;
    if (wide((1L << 40) + 4) || wide(0) || wide(5)) return 15;
    if (wide(LONG_MIN) != 6 || wide(LONG_MAX) != 7 || wide(1) != 8) return 16;
    for (int i = 1; i < 20; i++)
        if (duff(i) != i) return 17;

    /* the expression is only evaluated once */
    switch (next()) {
    case 0: case 1: case 2: case 3: return 18;
    case 4: break;
    default: return 19;
    }
    if (reads != 1) return 20;

    /* and it's converted before being compared */
    switch ((unsigned char)300) {
    case 44: break;
    default: return 21;
    }
    switch (reads) { default: reads = 5; }
    if (reads != 5) return 22;
    switch (next()) ;
    if (reads != 6) return 23;

    /* without any cases, the body can still be jumped to */
    goto inside;
    switch (reads) {
    inside:
        reads = 9;
        break;
        reads = 10;
    }
    return reads == 9 ? 0 : 24;
}
