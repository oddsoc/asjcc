/* Checks bool, true and false without <stdbool.h>. Returns the number of the
 * failed check. */

#if !true || false || defined true || defined bool
#error these aren't macros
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

/* A program can still have its own. */
int own_parameter(int bool) { return bool + 1; }

int own_variables(void) {
    int true = 5, false = 6;
    return true * false;
}

int own_type(void) {
    typedef long bool;
    bool x = 256;
    {
        enum { false = 3, true };
        x += true;
    }
    return x + sizeof(bool);
}

struct members { int bool, true, false; };

int own_labels(int n) {
    if (n) goto true;
    return 1;
true:
    return 2;
}

int main(void) {
    if (!yes || no || sizeof list != 4 || list[3] != 1) return 1;
    if (sizeof(bool) != 1 || sizeof(true) != 1 || sizeof false != 1) return 2;
    if (sizeof(true + 0) != sizeof(int) || true + true != 2) return 3;
    if (-true != -1 || ~false != -1 || !true != false) return 4;
    if (sizeof sized != 2 || ONE != 1 || NONE != 0) return 5;
    if (invert(true) || !invert(false) || invert(256)) return 6;
    if (constant(1) != 10 || constant(0) != 20) return 7;
    if (own_parameter(4) != 5 || own_variables() != 30) return 8;
    if (own_type() != 268) return 9;

    struct flags flags = {true, .b = 0.5};
    if (flags.a != true || flags.b != true) return 10;
    struct members members = {.true = 2, .false = 3, .bool = 4};
    if (members.bool != 4 || members.true != 2) return 11;
    if (own_labels(0) != 1 || own_labels(1) != 2) return 12;

    const bool *p = &list[1];
    bool x = (bool)512, *q = &x;
    if (*p || !*q || x != true || (int)(bool)0.5 != 1) return 13;
    x = no ? true : false;
    if (x) return 14;
    for (bool again = true; again; again = false) x++;
    if (x != true || !either(no, yes) || either(no, false)) return 15;
    return 0;
}
