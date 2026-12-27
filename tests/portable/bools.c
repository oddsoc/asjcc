/* Checks _Bool. Returns the number of the failed check. */
#define _GNU_SOURCE
#include <assert.h>
#include <stdbool.h>
#include <stdio.h>
#include <string.h>

struct flags { bool a : 1, b : 1; unsigned n : 6; bool whole; double d; };

bool yes = 256, no = 0.0, tiny = 1e-300, set = &no;
static bool list[4] = {2, 0, -1};
const bool address = &yes;
struct flags global = {4, 0, 33, 0.5, 2};

bool from_int(int n) { return n; }
bool from_long(long n) { return n; }
bool from_double(double d) { return d; }
bool from_float(float f) { return f; }
bool from_pointer(const void *p) { return p; }
int to_int(bool b) { return b; }
double to_double(bool b) { return b; }
struct flags invert(struct flags f) {
    f.a = !f.a;
    f.whole ^= 1;
    return f;
}

int main(void) {
    if (sizeof(bool) != 1 || sizeof(struct flags) != 16) return 1;
    if (yes != 1 || no != 0 || tiny != 1 || set != 1 || address != 1) return 2;
    if (list[0] != 1 || list[1] != 0 || list[2] != 1 || list[3]) return 3;
    if (!from_int(256) || !from_int(1 << 31) || from_int(0)) return 4;
    if (!from_long(1L << 40) || from_long(0)) return 5;
    if (!from_double(0.25) || from_double(-0.0) || !from_float(1e-40f))
        return 6;
    double zero = 0;
    if (!from_double(zero / zero)) return 7;
    if (!from_pointer(&yes) || from_pointer(NULL)) return 8;
    if (to_int(300) != 1 || to_int(.1) != 1 || to_double(7) != 1.0) return 9;
    if ((_Bool)0.5 + (_Bool)256 != 2 || (int)(bool)512 != 1) return 10;

    bool b = 0;
    if ((b = 1024) != 1 || b != 1) return 11;
    if (++b != 1 || b++ != 1 || b != 1) return 12;
    if (b-- != 1 || b != 0 || --b != 1 || b != 1) return 13;
    b += 255;
    if (b != 1) return 14;
    b *= 0.5;
    if (b != 1) return 15;
    b -= 1;
    if (b || !!b || (b |= 6) != 1) return 16;
    if (~b != -2 || -b != -1 || b - 2 > 0 || sizeof(b + b) != 4) return 17;

    if (global.a != 1 || global.b || global.n != 33 || !global.whole) return 18;
    struct flags f = invert(global);
    if (f.a || f.b || f.n != 33 || f.whole || f.d != 2) return 19;
    f.b = 2;
    f.b--;
    f.b--;
    if (f.b != 1 || f.a || f.n != 33) return 20;

    switch (b) {
    case true: break;
    default: return 21;
    }
    char text[16];
    snprintf(text, sizeof text, "%d %d", b, (bool)0);
    if (strcmp(text, "1 0")) return 22;
    bool *p = &b;
    *p = p;
    assert(*p);
    int counts[(bool)7 + 1];
    return sizeof counts == 8 ? 0 : 23;
}
