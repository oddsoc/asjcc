/* Checks hexadecimal floating point constants. */
#include <float.h>
#include <string.h>

static int is_same(const void *a, const void *b, int size) {
    return memcmp(a, b, size) == 0;
}
#define SAME(type, a, b) is_same(&(type){a}, &(type){b}, sizeof(type) == 16 ? 10 : sizeof(type))

int main(void) {
    if (0x1p0 != 1 || 0x1P+3 != 8 || 0x1p-1 != .5 || 0X.8p1 != 1) return 1;
    if (0x1.8p1 != 3 || 0xA.p0 != 10 || 0xap4 != 160 || 0x0p5 != 0) return 2;
    if (0x1.8p1f != 3.0f || 0x1.8p1L != 3.0L) return 3;
    if (sizeof 0x1p1 != sizeof(double) || sizeof 0x1p1F != sizeof(float)
        || sizeof 0x1p1l != sizeof(long double)) return 4;
    if (!SAME(double, 0x1.999999999999ap-4, 0.1)) return 5;
    if (!SAME(float, 0x1.99999ap-4f, 0.1f)) return 6;
#if LDBL_MANT_DIG == 64
    if (!SAME(long double, 0x1.999999999999999ap-4L, 0.1L)) return 7;
    if (!SAME(long double, 0x1p-63L, LDBL_EPSILON)) return 12;
#elif LDBL_MANT_DIG == 113
    if (0x1.999999999999999999999999999ap-4L != 0.1L) return 7;
    if (0x1p-112L != LDBL_EPSILON) return 12;
#endif
    if (!SAME(double, 0x1.fffffffffffffp1023, DBL_MAX)) return 8;
    if (!SAME(float, 0x1.fffffep127f, FLT_MAX)) return 9;
    if (!SAME(double, 0x1p-1022, DBL_MIN)) return 10;
    if (!SAME(double, 0x1p-1074, 4.9406564584124654e-324)) return 11;

    /* Halfway between two numbers, these go to the even one. */
    if (0x1.00000000000008p0 != 1 || 0x1.00000000000018p0 != 0x1.0000000000002p0)
        return 13;
    /* Just over halfway, even if it's by a long way down. */
    if (0x1.0000000000000800000000000000000000000001p0 != 0x1.0000000000001p0)
        return 14;
    /* Rounding this to a double first would lose the last bit. */
    if (0x1.0000010000000001p0f != 0x1.000002p0f) return 15;

    if (0x1p-2000 != 0 || 0x1p-1075 != 0 || 0x1.8p-1075 != 0x1p-1074) return 16;
    if (0x100000000000000000000000000000000000000p-152 != 1) return 17;
    if (0x0.0000000000000000000000000000000000000001p160 != 1) return 18;
    if (0x1e +1 != 31) return 19;
    return 0x1F != 31;
}
