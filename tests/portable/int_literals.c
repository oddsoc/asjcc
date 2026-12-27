/* Checks the types of integer constants. Returns the number of the failed check. */

unsigned int mask = 0xffffffff;
unsigned long wide_mask = 0xffffffffffffffff;
long sign_bit = 0x80000000;

int main(void) {
    /* int */
    if (sizeof(0x7fffffff) != 4) return 1;
    if (sizeof(017777777777) != 4) return 2;
    if (-1 >= 0x7fffffff) return 3;
    if (-1 >= 017777777777) return 4;
    if (-1 >= 0) return 5;

    /* unsigned int */
    if (sizeof(0x80000000) != 4) return 6;
    if (sizeof(0xffffffff) != 4) return 7;
    if (sizeof(020000000000) != 4) return 8;
    if (sizeof(037777777777) != 4) return 9;
    if (-1 < 0x80000000) return 10;
    if (-1 != 0xffffffff) return 11;
    if (-1 != 037777777777) return 12;
    if (0xffffffff + 1 != 0) return 13;
    if (-0x80000000 != 2147483648) return 14;
    if (~0xffffffff != 0) return 15;

    /* long */
    if (sizeof(0x100000000) != 8) return 16;
    if (sizeof(040000000000) != 8) return 17;
    if (-1 >= 0x100000000) return 18;
    if (-1 >= 0x7fffffffffffffff) return 19;
    if (-1 >= 0777777777777777777777) return 20;

    /* unsigned long */
    if (-1 < 0x8000000000000000) return 21;
    if (-1 != 0xffffffffffffffff) return 22;
    if (-1 != 01777777777777777777777) return 23;

    /* suffixes set the lowest rank */
    if (sizeof(0xffffffffL) != 8) return 24;
    if (-1 >= 0xffffffffL) return 25;
    if (-1 >= 0xffffffffLL) return 26;
    if (-1 != 0xffffffffffffffffL) return 27;
    if (-1 != 0xffffffffffffffffLL) return 28;
    if (sizeof(0x1U) != 4) return 29;
    if (-1 < 0x1U) return 30;
    if (sizeof(0x100000000U) != 8) return 31;

    /* decimal constants stay signed */
    if (sizeof(2147483647) != 4) return 32;
    if (sizeof(2147483648) != 8) return 33;
    if (sizeof(4294967295) != 8) return 34;
    if (-1 >= 4294967295) return 35;
    if (-2147483648 >= 0) return 36;

    /* static initialisers and case labels */
    if (mask != 4294967295) return 37;
    if (wide_mask != 18446744073709551615UL) return 38;
    if (sign_bit != 2147483648) return 39;
    switch (mask) {
        case 0xffffffff: break;
        default: return 40;
    }

    /* suffix spellings */
    if (-1 != 0xffffffffffffffffllu) return 41;
    if (-1 != 18446744073709551615LLU) return 42;
    if (-1 != 18446744073709551615llU) return 43;
    if (-1 != 18446744073709551615ull) return 44;
    if (-1 != 18446744073709551615lu) return 45;
    if (-1 >= 1ll) return 46;

    return 0;
}
