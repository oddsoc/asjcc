/* Checks offsetof. Returns the number of the failed check. */
#include <stddef.h>
#include <stdint.h>

#define OLD_OFFSET(type, member) ((size_t)&((type *)0)->member)

struct point { char tag; int x, y; };
struct item {
    char kind;
    struct point points[4];
    union { long number; struct { short low, high; }; };
    double grid[3][5];
    char rest[];
};
typedef struct item item;

enum { POINTS = offsetof(struct item, points), HIGH = offsetof(item, high) };
char sized[offsetof(struct item, rest)];
char old[OLD_OFFSET(struct item, points[1].y)];
static const struct { int offset; size_t size; } fields[] = {
    {offsetof(item, kind), sizeof(char)},
    {offsetof(item, points[2].x), sizeof(int)},
    {offsetof(item, grid[1][2]), sizeof(double)},
};
struct aligned { char before; long after; char bits[offsetof(item, low)]; };

int classify(size_t offset) {
    switch (offset) {
    case offsetof(item, kind): return 1;
    case offsetof(item, points): return 2;
    case offsetof(item, number): return 3;
    default: return 0;
    }
}

int main(void) {
    if (POINTS != 4 || HIGH != 58 || sizeof sized != 184) return 1;
    if (sizeof old != 24 || sizeof(struct aligned) != 72) return 2;
    if (fields[0].offset || fields[1].offset != 32) return 3;
    if (fields[2].offset != 120) return 4;
    if (classify(0) != 1 || classify(4) != 2 || classify(56) != 3) return 5;
    if (sizeof offsetof(item, kind) != 8 || offsetof(item, kind) - 1 < 0)
        return 6;

    int n = 3;
    if (offsetof(item, points[n].y) != 48) return 7;
    if (offsetof(item, points[n - 1]) + offsetof(struct point, x) != 32)
        return 8;

    item one;
    int *x = &one.points[1].x;
    item *found = (item *)((char *)x - offsetof(item, points[1].x));
    if (found != &one) return 9;
    if ((uintptr_t)(void *)16 != 16) return 10;
    return 0;
}
