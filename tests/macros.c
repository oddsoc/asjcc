/* This is preprocessed with -E, and then compiled. Returns the number of the
 * failed check. */
#define STRING(...) #__VA_ARGS__
#define EXPANDED(...) STRING(__VA_ARGS__)
#define JOIN(a, b) a ## b
#define MAX(a, b) ((a) > (b) ? (a) : (b))
#define SUM(first, ...) (first __VA_OPT__(+ sum(__VA_ARGS__, 0)))
#define EMPTY
#define NEGATE(x) -x

#if defined(OPTION) && OPTION == 42 && !defined REMOVED
#define OPTIONS_WORK 1
#else
#define OPTIONS_WORK 0
#endif

static int same(const char *a, const char *b) {
    while (*a && *a == *b) a++, b++;
    return *a == *b;
}
static int sum(int a, int b, int c) { return a + b + c; }

int main(void) {
    int JOIN(x, 1) = 5;
    int line = MAX(
        __LINE__,
        1);

    if (!OPTIONS_WORK) return 1;
    if (MAX(x1, 3) != 5 || MAX(3, x1 + 1) != 6) return 2;
    if (SUM(1) != 1 || SUM(1, 2, 3) != 6) return 3;
    if (!same(STRING( a  "b\n" /* c */ 'd' ), "a \"b\\n\" 'd'")) return 4;
    if (!same(EXPANDED(MAX(1, JOIN(2, 3))), "((1) > (23) ? (1) : (23))")) return 5;
    if (NEGATE(-x1) EMPTY != 5) return 6;
    if (line != 26 || __LINE__ != 35) return 7;
#ifdef __CHAR_UNSIGNED__
#define IS_NEGATIVE(c) ((c) == 255)
#else
#define IS_NEGATIVE(c) ((c) < 0)
#endif
#if IS_NEGATIVE('\377') && -1 > 0u && 7 / 2 * 2 == 6
    return 0;
#else
    return 8;
#endif
}
