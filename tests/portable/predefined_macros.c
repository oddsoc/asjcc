/* Checks macros which are always defined, so this has no directives of its own.
   Returns the number of the failed check. */
_Pragma("STDC FP_CONTRACT ON")

int main(void) {
    if (__LINE__ != 6) return 1;
    if (sizeof __FILE__ < sizeof "predefined_macros.c") return 2;
    if (sizeof __DATE__ != 12 || sizeof __TIME__ != 9) return 3;
    if (__STDC__ != 1 || __STDC_HOSTED__ != 1) return 4;
    if (__STDC_VERSION__ < 199901L) return 5;
    if (__DATE__[3] != ' ' || __DATE__[7] != '2') return 6;
    if (__TIME__[2] != ':' || __TIME__[5] != ':') return 7;
    if (__ASJCC__ != 1) return 8;

    if (sizeof(__SIZE_TYPE__) != __SIZEOF_SIZE_T__) return 9;
    if (sizeof(__INT64_TYPE__) != 8 || (__INT64_TYPE__)-1 > 0) return 10;
    if (sizeof(__UINT16_TYPE__) != 2 || (__UINT16_TYPE__)-1 < 0) return 11;
    if ((__SIZE_TYPE__)-1 != __SIZE_MAX__) return 12;
    if ((unsigned)__INT_MAX__ + 1 != 1u << 31) return 13;
    if (__UINT64_C(1) << 63 >> 63 != 1) return 14;
    int order = __BYTE_ORDER__;
    if (*(char *)&order != (char)__ORDER_LITTLE_ENDIAN__) return 15;
    return 0;
}
