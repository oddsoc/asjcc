/* These have values, but standard C doesn't count them as integer constant
 * expressions. Other compilers accept them too, so they're only warnings. */
struct pair { int a, b; };

#define OLD_OFFSET(type, member) ((unsigned long)&((type *)0)->member)

_Static_assert((int)(1.0 + 1.0) == 2, "arithmetic on doubles");
_Static_assert(OLD_OFFSET(struct pair, b) == 4, "an address");
enum { FROM_DOUBLES = 1.0 < 2.0, FROM_LITERAL = 1 ? 2 : (int){0} };
int file_scope[(int)(1.0 + 1)];
struct bits { int x : (int)(1.0 + 1); };

int choose(int n) {
    static int inside[(int)(1.0 + 1)];
    switch (n) {
    case (int)(1.0 + 1): return inside[0];
    }
    return 0;
}

/* There's nothing wrong with these. */
_Static_assert((int)1.5 == 1 && sizeof(struct pair) == 8, "constants");
_Static_assert(__builtin_offsetof(struct pair, b) == 4, "offsetof");
enum { THREE = 3, FOUR = THREE + 1 };
int valid(int n) {
    int automatic[(int)(1.0 + 1)];
    automatic[0] = n;
    switch (n) {
    case __builtin_offsetof(struct pair, b) + 1:
    case FOUR ? 7 : 8: return automatic[0];
    }
    return 0;
}
