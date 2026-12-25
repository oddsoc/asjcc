/* Checks macros which are always defined, so this has no directives of its own.
   Returns the number of the failed check. */
_Pragma("STDC FP_CONTRACT ON")

int main(void) {
    if (__LINE__ != 6) return 1;
    if (sizeof __FILE__ < sizeof "predefined_macros.c") return 2;
    if (sizeof __DATE__ != 12 || sizeof __TIME__ != 9) return 3;
    if (__STDC__ != 1 || __STDC_HOSTED__ != 1) return 4;
    if (__STDC_VERSION__ < 199901L) return 5;
    return 0;
}
