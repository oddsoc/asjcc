/* Without a u, a decimal constant can't be unsigned in standard C. */
#if 9223372036854775808 > 0
unsigned long large = 9223372036854775808;
#endif
long lowest = -9223372036854775808;
unsigned long long suffixed = 18446744073709551615LL;

/* This is only reported once, although it's parsed more than once. */
int repeated(int n) {
    switch (n) case 9223372036854775808 > 0: return 1;
    return 0;
}

/* There's nothing wrong with these. */
#if 9223372036854775808u > 0 && 0x8000000000000000 > 0
unsigned long valid[] = {9223372036854775808u, 0x8000000000000000,
                         01777777777777777777777, 0xFFFFFFFFFFFFFFFFLL};
long highest = 9223372036854775807;
#endif
