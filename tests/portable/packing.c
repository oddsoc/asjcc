/* Checks #pragma pack. Returns the number of the failed check. */
#include <stddef.h>

struct normal { char a; long b; };

#pragma pack(push, 1)
struct one { char a; long b; short c; };
struct aligned_member { char a; int b __attribute__((aligned(8))); };
struct __attribute__((aligned(8))) aligned_struct { char a; int b; };
union either { char a[5]; int b; };
struct bits { char a; int b : 20; int c : 14; long d : 60; };
struct zero { char a; int : 0; char b; };
#pragma pack(push)
#pragma pack(2)
struct two { char a; long b; short c; };
struct holder { char a; struct one b; struct normal c; };
#pragma pack(pop)
struct one_again { char a; int b; };
#pragma pack(pop)
struct normal_again { char a; int b; };

#pragma pack(push, outer, 4)
#pragma pack(push, 2)
struct inner { char a; long b; };
#pragma pack(pop, outer)
struct after_outer { char a; long b; };

/* It's the end of the struct which counts. */
struct changes { char a;
#pragma pack(1)
    int b; };
#pragma pack()

/* Bit-fields follow on from each other whatever the limit is. */
#pragma pack(16)
struct crossing { signed char a : 5; char b : 6; int c : 30; };
#pragma pack(0)
struct not_crossing { char a : 5; char b : 6; int c : 30; };

#define SAME(x) x
#define PACKED(...) _Pragma("pack(push, 1)") __VA_ARGS__ _Pragma("pack(pop)")
PACKED(struct by_macro { char a; int b; };)
SAME(struct before { char a; int b; };
     PACKED(struct between { char a; int b; };)
     struct after { char a; int b; };)

struct one packed[3] = {{1, 2, 3}, {4, 5, 6}, {.c = 9, .b = -8}};

struct one swap(struct one x) {
    struct one y = {x.c, x.a, x.b};
    return y;
}

long sum(int n, struct bits x, struct by_macro y) {
    return n + x.a + x.b + x.c + x.d + y.a + y.b;
}

int main(void) {
    if (sizeof(struct normal) != 16) return 1;
    if (sizeof(struct one) != 11 || offsetof(struct one, c) != 9) return 2;
    if (sizeof(struct aligned_member) != 5) return 3;
    if (sizeof(struct aligned_struct) != 8) return 4;
    if (offsetof(struct aligned_struct, b) != 1) return 5;
    if (sizeof(union either) != 5) return 6;
    if (sizeof(struct bits) != 13) return 7;
    if (sizeof(struct zero) != 5) return 8;
    if (sizeof(struct two) != 12 || offsetof(struct two, b) != 2) return 9;
    if (sizeof(struct holder) != 28) return 10;
    if (offsetof(struct holder, c) != 12) return 11;
    if (sizeof(struct one_again) != 5) return 12;
    if (sizeof(struct normal_again) != 8) return 13;
    if (sizeof(struct inner) != 10) return 14;
    if (sizeof(struct after_outer) != 16) return 15;
    if (sizeof(struct changes) != 5) return 16;
    if (sizeof(struct crossing) != 8) return 17;
    if (sizeof(struct not_crossing) != 8) return 18;
    if (sizeof(struct by_macro) != 5) return 19;
    if (sizeof(struct before) != 8 || sizeof(struct after) != 8) return 20;
    if (sizeof(struct between) != 5) return 21;

    if (packed[1].a != 4 || packed[1].b != 5 || packed[1].c != 6) return 22;
    if (((char *)packed)[31] != 9 || packed[2].b != -8) return 23;

    struct one x = swap(packed[1]);
    if (x.a != 6 || x.b != 4 || x.c != 5) return 24;

    struct bits b = {1, -500000, 8000, 1L << 58};
    b.d -= 1;
    b.c++;
    if (b.a != 1 || b.b != -500000 || b.c != 8001) return 25;
    if (b.d != (1L << 58) - 1) return 26;

    struct by_macro m = {3, 100000};
    if (sum(2, b, m) != 2 + 1 - 500000 + 8001 + (1L << 58) - 1 + 3 + 100000)
        return 27;

    struct crossing c = {-9, 21, 1 << 28};
    unsigned char *bytes = (unsigned char *)&c;
    if (bytes[0] != 0xb7 || bytes[1] != 2) return 28;
    if (c.a != -9 || c.b != 21 || c.c != 1 << 28) return 29;

    return 0;
}
