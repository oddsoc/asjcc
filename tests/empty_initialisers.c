/* Checks initialisers with nothing in them, and scalars in braces. Returns the
 * number of the failed check. */
#include <string.h>

struct point { int x; double y; };
struct shape { char name[5]; struct point points[2]; struct point *next; };
struct bits { unsigned a : 3, b : 5; int c; };
union number { long l; char c; };
enum colour { RED, GREEN };

int count = {}, seven = {7}, trailing = {8,};
double real = {};
int *pointer = {};
enum colour colour = {};
int list[3] = {};
int grid[][2] = {{}, {1}, {}};
struct shape shape = {};
struct shape shapes[2] = {{}, {.name = {}, .points = {{}, {3, 4}}}};
union number number = {};
struct bits bits = {};

/* Leaves something other than zeros on the stack. */
void dirty(void) {
    volatile char bytes[512];
    for (int i = 0; i < 512; i++) bytes[i] = 0x55;
}

int is_zero(const void *object, int size) {
    const char *bytes = object;
    for (int i = 0; i < size; i++) if (bytes[i]) return 0;
    return 1;
}

int locals(void) {
    int n = {}, m = {5}, a[5] = {};
    double d = {}, e = {2.5};
    long *p = {}, *q = {0};
    _Bool b = {}, c = {3};
    char text[8] = {};
    struct shape s = {};
    struct bits f = {};
    union number u = {};
    struct shape t = {"abc", {{1, 2}, {}}, {}};
    int g[2][2] = {{1, 2}, {}};
    static int kept = {};
    static struct point fixed = {};

    if (n || m != 5 || !is_zero(a, sizeof a)) return 1;
    if (d != 0 || e != 2.5 || p || q || b || c != 1) return 2;
    if (!is_zero(text, sizeof text)) return 3;
    if (!is_zero(s.name, 5) || s.points[0].x || s.points[1].y || s.next)
        return 4;
    if (f.a || f.b || f.c || u.l) return 5;
    if (strcmp(t.name, "abc") || t.points[0].y != 2 || t.points[1].x
        || t.points[1].y || t.next) return 6;
    if (g[0][1] != 2 || g[1][0] || g[1][1]) return 7;
    if (kept || fixed.x || fixed.y) return 8;
    return 0;
}

/* An empty list replaces what was there before. */
int replaced(void) {
    struct shape s = {"abc", .points[1] = {5, 6}, .points = {}, .name = {}};
    int a[3] = {1, 2, 3, [1] = {}};
    return s.name[0] || s.points[1].x || s.points[1].y || a[0] != 1 || a[1]
        || a[2] != 3;
}

int main(void) {
    if (count || seven != 7 || trailing != 8 || real != 0 || pointer) return 11;
    if (colour != RED || !is_zero(list, sizeof list)) return 12;
    if (sizeof grid != 24 || grid[0][0] || grid[1][0] != 1 || grid[2][1])
        return 13;
    if (!is_zero(&shape, sizeof shape) || !is_zero(&shapes[0], sizeof shape))
        return 14;
    if (shapes[1].points[1].x != 3 || shapes[1].points[1].y != 4) return 15;
    if (number.l || !is_zero(&bits, sizeof bits)) return 16;
    dirty();
    int failed = locals();
    if (failed) return failed;
    dirty();
    if (replaced()) return 17;
    return 0;
}
