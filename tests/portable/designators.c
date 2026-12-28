/* Checks designated initialisers. Returns the number of the failed check. */
#include <stddef.h>

struct point { int x, y; };
struct shape {
    char name[6];
    struct point from, to[3];
    union { long number; char *text; };
    unsigned kind : 3, : 4, size : 9;
    int (*call)(int);
};
union value { char c; struct point p; double d; };

int twice(int n) { return n * 2; }
int order;
int next(int n) { order = order * 10 + n; return n; }

int numbers[] = { [3] = 30, 40, [1] = 10, 20, [6] = 60 };
enum { RED, GREEN, BLUE, COLOURS };
static const char *names[COLOURS] = { [BLUE] = "blue", [RED] = "red" };
int grid[3][4] = { [1] = { [2] = 5, 6 }, [2][1] = 7, 8, [0][3] = 9, 10 };
struct shape shapes[] = {
    [1] = { .to[1] = { .y = 4 }, .name = "one", .size = 300, .call = twice },
    [0].from.y = 3, 5, 6, [0].to[2].x = 8,
};
union value values[2] = { { .p = { .y = 3 } }, { .d = 2.5 } };
int *inside = &shapes[1].to[1].y;

int main(void) {
    if (sizeof numbers != 7 * sizeof(int)) return 1;
    if (numbers[0] || numbers[1] != 10 || numbers[2] != 20) return 2;
    if (numbers[3] != 30 || numbers[4] != 40 || numbers[5]) return 3;
    if (names[GREEN] || names[BLUE][0] != 'b' || names[RED][0] != 'r') return 4;
    if (grid[1][2] != 5 || grid[1][3] != 6 || grid[1][1]) return 5;
    if (grid[2][1] != 7 || grid[2][2] != 8 || grid[0][3] != 9) return 6;
    if (grid[1][0] != 10 || grid[0][0]) return 7;

    struct shape *s = shapes;
    if (sizeof shapes != 2 * sizeof *s || s[1].to[0].y || *inside != 4) return 8;
    if (s[1].name[2] != 'e' || s[1].size != 300 || s[1].kind) return 9;
    if (s[1].call(4) != 8 || s[0].call) return 10;
    if (s[0].from.x || s[0].from.y != 3 || s[0].to[0].x != 5) return 11;
    if (s[0].to[0].y != 6 || s[0].to[1].x || s[0].to[2].x != 8) return 12;
    if (values[0].p.x || values[0].p.y != 3 || values[1].d != 2.5) return 13;

    /* the rest of what was there is kept if only part of it is replaced */
    struct shape a = { .name = "abc", .name[1] = 'x', .from = { 1, 2 },
                       .from.x = 3, .text = "text", .kind = 2, 4 };
    if (a.name[0] != 'a' || a.name[1] != 'x' || a.name[2] != 'c') return 14;
    if (a.name[3] || a.name[4] || a.from.x != 3 || a.from.y != 2) return 15;
    if (a.text[3] != 't' || a.kind != 2 || a.size != 4 || a.call) return 16;
    if (a.to[0].x || a.to[2].y) return 17;

    /* and that's so even if it came from an expression */
    struct point p = { 8, 9 };
    struct shape b = { .from = p, .to[0] = p, p, .to[0].y = 7, .number = 5 };
    if (b.from.y != 9 || b.to[1].x != 8 || b.number != 5) return 18;
    if (b.to[0].x != 8 || b.to[0].y != 7 || b.name[0]) return 19;

    union value v = { .d = 1, .p.x = 6, .p.y = 7 };
    if (v.p.x != 6 || v.p.y != 7) return 20;
    int local[] = { [2] = 3, [0] = next(1), next(2), [5] = 6 };
    if (sizeof local != 24 || order != 12) return 21;
    if (local[1] != 2 || local[2] != 3 || local[3] || local[4]) return 22;
    static struct point fixed[] = { [2].y = 1, { .x = 2 }, [0] = { 3 } };
    if (sizeof fixed != 32 || fixed[2].y != 1 || fixed[3].x != 2) return 23;
    if (fixed[0].x != 3 || fixed[1].x || fixed[2].x) return 24;
    return 0;
}
