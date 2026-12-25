/* Checks that a program can have its own bool. Returns the number of the failed
 * check. */
typedef enum { false, true } bool;

static bool yes = true;

bool same(bool value) { return value; }

int main(void) {
    if (sizeof(bool) != 4 || sizeof(true) != 4) return 1;
    if (yes != 1 || same(5) != 5 || false) return 2;
    return 0;
}
