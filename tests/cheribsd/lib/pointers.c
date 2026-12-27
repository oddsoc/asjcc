/* What tests/purecap/bare/start.S has for the tests which run without CheriBSD. */

#include <cheriintrin.h>

void *set_bounds(void *ptr, unsigned long size) {
    return cheri_bounds_set(ptr, size);
}

unsigned long length_of(const void *ptr) { return cheri_length_get(ptr); }
unsigned long base_of(const void *ptr) { return cheri_base_get(ptr); }
int has_tag(const void *ptr) { return cheri_tag_get(ptr); }
