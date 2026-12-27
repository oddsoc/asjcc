/* Checks the functions in cheriintrin.h. Returns the number of the failed
   check. */

#include <cheriintrin.h>
#include <stddef.h>
#include <stdint.h>

static int numbers[8] = {0, 1, 2, 3, 4, 5, 6, 7};
static char large[100000];

static int function(void) { return 5; }

static size_t length_of_parameter(int value) { return cheri_length_get(&value); }

int main(void) {
    int local[3] = {1, 2, 3}, single = 9;
    int *ptr = &numbers[2];
    volatile size_t size = 8;

    _Static_assert(_Generic(cheri_bounds_set(ptr, 4), int *: 1, default: 0), "");
    _Static_assert(_Generic(cheri_length_get(ptr), size_t: 1, default: 0), "");

    if (!cheri_tag_get(ptr) || !cheri_is_valid(numbers)) return 1;
    if (cheri_address_get(ptr) != (size_t)ptr) return 2;
    if (cheri_base_get(ptr) != (size_t)numbers) return 3;
    if (cheri_length_get(ptr) != sizeof numbers) return 4;
    if (cheri_offset_get(ptr) != 8) return 5;
    if (cheri_length_get(local) != sizeof local) return 6;
    if (cheri_length_get(&single) != 4 || length_of_parameter(3) != 4) return 7;
    if (cheri_length_get("four") != 5) return 8;
    if (cheri_length_get(large) < sizeof large) return 9;

    /* Changing the address keeps the bounds. */
    if (*cheri_address_set(ptr, (size_t)&numbers[5]) != 5) return 10;
    if (*cheri_offset_set(ptr, 12) != 3) return 11;
    if (cheri_is_valid((void *)cheri_address_get(ptr))) return 12;

    int *part = cheri_bounds_set(ptr, size);
    if (!cheri_is_valid(part) || cheri_length_get(part) != 8) return 13;
    if (cheri_offset_get(part) != 0 || part[1] != 3) return 14;
    if (cheri_length_get(cheri_bounds_set_exact(ptr, 4)) != 4) return 15;
    if (cheri_is_valid(cheri_bounds_set(part, 12))) return 16;

    int perms = cheri_perms_get(ptr);
    if (!(perms & CHERI_PERM_READ) || !(perms & CHERI_PERM_WRITE)) return 17;
    const int *read_only = cheri_perms_clear(ptr, CHERI_PERM_WRITE);
    if (cheri_perms_get(read_only) & CHERI_PERM_WRITE) return 18;
    if (!cheri_is_valid(read_only) || *read_only != 2) return 19;
    if (cheri_perms_get(cheri_perms_and(ptr, CHERI_PERM_READ))
            & CHERI_PERM_CAP)
        return 20;

    if (cheri_is_valid(cheri_tag_clear(ptr))) return 21;
    if (cheri_address_get(cheri_tag_clear(ptr)) != (size_t)ptr) return 22;
    if (cheri_tag_clear(ptr) != ptr) return 23;
    if (cheri_is_equal_exact(cheri_tag_clear(ptr), ptr)) return 24;
    if (!cheri_is_equal_exact(ptr, &numbers[2])) return 25;

    /* A function can only be called. */
    if (cheri_is_sealed(ptr) || !cheri_is_unsealed(ptr)) return 26;
    if (!cheri_is_sentry(function) || !cheri_is_sealed(function)) return 27;
    if (function() != 5) return 28;

    uintptr_t integer = (uintptr_t)ptr;
    if (cheri_length_get(integer) != sizeof numbers) return 29;
    if (*(int *)cheri_address_set(integer, (size_t)numbers + 4) != 1) return 30;
    return 0;
}
