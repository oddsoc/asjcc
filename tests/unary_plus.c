/* Checks unary plus. Returns the number of the failed check. */
int global = +5;
double global_double = +1.5;

int next(int *p) {
    *p = *p + 1;
    return *p;
}

int main(void) {
    int i = 7;
    int calls = 0;
    signed char c = -3;
    unsigned char uc = 200;
    unsigned int u = 4000000000u;
    double d = -2.5;

    if (global != 5) return 1;
    if (global_double != 1.5) return 2;
    if (+i != 7) return 3;
    if (+-i != -7) return 4;
    if (-+i != -7) return 5;
    if (+ +i != 7) return 6;
    if (1 + +i != 8) return 7;
    if (1 - +i != -6) return 8;
    if (+d != -2.5) return 9;
    if (+u != 4000000000u) return 10;

    /* the operand is promoted */
    if (sizeof(+c) != 4) return 11;
    if (+c != -3) return 12;
    if (sizeof(+uc) != 4) return 13;
    if (+uc != 200) return 14;
    if (sizeof(+d) != 8) return 15;

    if (+next(&calls) != 1) return 16;
    if (calls != 1) return 17;
    if (+i++ != 7) return 18;
    if (i != 8) return 19;
    if (+(i = 3) * 2 != 6) return 20;

    switch (i) {
        case +3: break;
        default: return 21;
    }

    return 0;
}
