/* Checks bool, true and false without <stdbool.h>. Returns the number of the
 * failed check. */

#if !true || false || defined true || defined bool || __STDC_VERSION__ < 202311L
#error this isn't C23
#endif

bool yes = true, no = false;
static const bool list[] = {true, false, true, 5};
char sized[true + 1];
enum { ONE = true, NONE = false };
struct flags { bool a : 1; bool b; };

bool invert(bool value) { return !value; }
bool either(bool, bool);
bool either(bool a, bool b) { return a || b; }

int constant(int n) {
    switch (n) {
    case true: return 10;
    case false: return 20;
    default: return 30;
    }
}

int main(void) {
    if (!yes || no || sizeof list != 4 || list[3] != 1) return 1;
    if (sizeof(bool) != 1 || sizeof(true) != 1 || sizeof false != 1) return 2;
    if (sizeof(true + 0) != sizeof(int) || true + true != 2) return 3;
    if (-true != -1 || ~false != -1 || !true != false) return 4;
    if (sizeof sized != 2 || ONE != 1 || NONE != 0) return 5;
    if (invert(true) || !invert(false) || invert(256)) return 6;
    if (constant(1) != 10 || constant(0) != 20) return 7;

    struct flags flags = {true, .b = 0.5};
    if (flags.a != true || flags.b != true) return 8;

    const bool *p = &list[1];
    bool x = (bool)512, *q = &x;
    if (*p || !*q || x != true || (int)(bool)0.5 != 1) return 9;
    x = no ? true : false;
    if (x) return 10;
    for (bool again = true; again; again = false) x++;
    if (x != true || !either(no, yes) || either(no, false)) return 11;
    return 0;
}
