/* Checks integers which can hold a pointer. Returns the number of the failed
   check. */

#include <stdarg.h>
#include <stddef.h>
#include <stdint.h>

int has_tag(const volatile void *ptr);
size_t length_of(const volatile void *ptr);

_Static_assert(sizeof(uintptr_t) == 16 && _Alignof(intptr_t) == 16, "");
_Static_assert((uintptr_t)-1 == 0xffffffffffffffff && (intptr_t)-1 < 0, "");
_Static_assert(((uintptr_t)1 << 40) >> 38 == 4, "");
_Static_assert(_Generic((uintptr_t)1 + 1ul, uintptr_t: 1, default: 0), "");
_Static_assert(_Generic((intptr_t)1 + 1, intptr_t: 1, default: 0), "");
_Static_assert(_Generic((intptr_t)1 + 1ul, uintptr_t: 1, default: 0), "");
_Static_assert(_Generic((uintptr_t)1 + 1.0, double: 1, default: 0), "");

struct tagged { char kind; uintptr_t value; };

int numbers[8] = {0, 1, 2, 3, 4, 5, 6, 7};
uintptr_t global = (uintptr_t)&numbers[2];
intptr_t negative = -5;
struct tagged list[2] = {{'a', (uintptr_t)numbers}, {'b', 9}};

static int works(uintptr_t value, int expected) {
    return has_tag((void *)value) && *(int *)value == expected;
}

static uintptr_t align_down(uintptr_t value, size_t alignment) {
    return value & ~(alignment - 1);
}

static int variadic(int count, ...) {
    va_list args;
    int total = 0;
    va_start(args, count);
    while (count--) total += *(int *)va_arg(args, uintptr_t);
    va_end(args);
    return total;
}

static struct tagged make(int *ptr) {
    struct tagged made = {'m', (uintptr_t)ptr};
    return made;
}

int main(void) {
    int *ptr = &numbers[3];
    uintptr_t value = (uintptr_t)ptr, copy = value;

    if (!works(value, 3) || !works(global, 2) || !works(list[0].value, 0))
        return 1;
    if (negative != -5 || list[1].value != 9 || has_tag((void *)negative))
        return 2;

    /* The result comes from the side which was a pointer. */
    if (!works(value + 4, 4) || !works(4 + value, 4)) return 3;
    if (!works(value - 4, 2) || !works(value | 0, 3)) return 4;
    if (!works(0 | value, 3) || !works(value ^ 0, 3)) return 5;
    if (!works(align_down(value + 3, 4), 3)) return 6;
    if ((value + 4) - value != 4 || has_tag((void *)((uintptr_t)4 + 4)))
        return 7;

    value += 4;
    if (!works(value, 4)) return 8;
    value -= 8;
    if (!works(value, 2)) return 9;
    value |= 1;
    if (!(value & 1) || !works(value & ~1, 2) || !works(value ^ 1, 2))
        return 10;
    value--;
    if (!works(value++, 2) || !works(--value, 2)) return 11;

    if (value == copy || value > copy || !(value < copy) || !value) return 12;
    if (value != (uintptr_t)&numbers[2] || (_Bool)value != 1) return 13;
    if (length_of((void *)value) != sizeof numbers) return 14;

    /* Anything else only gets the address. */
    long address = value;
    if (address != (long)&numbers[2] || has_tag((void *)(uintptr_t)address))
        return 15;
    if ((int)(value - (uintptr_t)numbers) != 8) return 16;
    if ((double)(uintptr_t)3 != 3.0 || (uintptr_t)2.5 != 2) return 17;

    intptr_t small = 7;
    if (small * 3 != 21 || small / 2 != 3 || small % 4 != 3) return 18;
    if (-small != -7 || ~small != -8 || !small || small << 2 != 28) return 19;
    if (-small >> 1 != -4 || (uintptr_t)-small >> 63 != 1) return 20;
    if (small + 1.5 != 8.5 || numbers[small] != 7) return 21;
    switch (small) {
        case 7: break;
        default: return 22;
    }

    if (variadic(2, copy, value) != 5) return 23;
    if (!works(make(ptr).value, 3) || make(ptr).kind != 'm') return 24;
    if (!works(small ? copy : 0, 3) || (small ? 0 : copy)) return 25;
    return 0;
}
