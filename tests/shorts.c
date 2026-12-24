/* Checks short. Returns the number of the failed check. */
typedef unsigned short u16;
struct packed { char c; short s; u16 u; int i; };
struct three { short a, b, c; };

short global = -5;
unsigned short int all = 65535;
static signed short table[3] = {1, -2, 70000 - 65536};
int short order = 7;
short small[(short)65539];

short add(short a, short b) { return a + b; }
u16 wrap(u16 a) { return a + 1; }
int widen(short s) { return s; }
unsigned int widen_unsigned(short s) { return s; }
struct three make(short a, short b) {
    struct three t = {a, b, a - b};
    return t;
}
long many(short a, short b, short c, short d, short e, short f, short g,
          u16 h) {
    return a + b * 2 + c * 3 + d * 4 + e * 5 + f * 6 + g * 7 + h * 8L;
}
int sum(const short *list, int n) {
    int total = 0;
    while (n--)
        total += *list++;
    return total;
}

int main(void) {
    if (sizeof(short) != 2 || sizeof(struct packed) != 12) return 1;
    if (sizeof(struct three) != 6 || sizeof(small) != 6) return 2;
    if (global != -5 || all != 65535 || order != 7) return 3;
    if (table[1] != -2 || table[2] != 4464) return 4;

    /* arithmetic is done as int */
    short a = 32767, b = 1;
    if (a + b != 32768 || sizeof(a + b) != 4) return 5;
    if (add(a, b) != -32768 || wrap(all) != 0) return 6;
    u16 u = 1;
    if (u - 2 > 0 || ~u >= 0 || -u != -1) return 7;
    a++;
    if (a != -32768) return 8;
    a--;
    u -= 2;
    if (a != 32767 || u != 65535) return 9;
    u <<= 4;
    u /= 16;
    if (u != 4095 || (short)(u << 4) >> 4 != -1) return 10;

    /* conversions */
    if (widen(-3) != -3 || widen_unsigned(-1) != 4294967295u) return 11;
    if ((short)100000 != -31072 || (u16)-1 != 65535) return 12;
    long l = 0x12345678;
    short from_long = l;
    char from_short = from_long;
    if (from_long != 0x5678 || from_short != 0x78) return 13;
    if ((long)global != -5 || (unsigned long)all != 65535) return 14;
    double d = global;
    if (d != -5.0 || (short)-7.9 != -7 || (u16)65535.5 != 65535) return 15;
    d = all;
    u16 from_double = d;
    if (from_double != 65535) return 16;

    struct packed p = {1, -2, 3, 4};
    p.s += p.u;
    if (p.s != 1 || p.c != 1 || p.u != 3 || p.i != 4) return 17;
    struct three t = make(5, 8);
    if (t.a != 5 || t.b != 8 || t.c != -3 || sum(&t.a, 3) != 10) return 18;
    if (many(1, 2, 3, 4, 5, 6, -7, 65535) != 524322) return 19;

    switch (global) {
    case -5: break;
    default: return 20;
    }
    if (!global || (b ? a : u) != 32767) return 21;
    short *ptr = table;
    if (*++ptr != -2 || ptr - table != 1 || ptr[1] != 4464) return 22;
    volatile short v = 3;
    v *= -3;
    if (v != -9 || b < global) return 23;
    return 0;
}
