/* A program without the C library can have functions with the same names, which do
 * something else. Returns the number of the failed check. */
double fabs(double x) { return x + 1; }
double sqrt(double x) { return x - 1; }
static unsigned long strlen(const char *text) { return *text; }
static float fabsf(float x) { return x * 2; }

int main(void) {
    volatile double x = -3;
    volatile float y = -3;
    if (fabs(x) != -2) return 1;
    if (fabsf(y) != -6) return 2;
    if (sqrt(x) != -4) return 3;
    if (strlen("A") != 'A') return 4;
    return 0;
}
