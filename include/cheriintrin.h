#ifndef __CHERIINTRIN_H
#define __CHERIINTRIN_H

#ifndef __CHERI__
#error "<cheriintrin.h> needs a target which has capabilities"
#endif

#define cheri_address_get(x) __builtin_cheri_address_get(x)
#define cheri_address_set(x, y) __builtin_cheri_address_set((x), (y))
#define cheri_base_get(x) __builtin_cheri_base_get(x)
#define cheri_length_get(x) __builtin_cheri_length_get(x)
#define cheri_offset_get(x) __builtin_cheri_offset_get(x)
#define cheri_offset_set(x, y) __builtin_cheri_offset_set((x), (y))
#define cheri_tag_clear(x) __builtin_cheri_tag_clear(x)
#define cheri_tag_get(x) __builtin_cheri_tag_get(x)
#define cheri_is_valid(x) __builtin_cheri_tag_get(x)
#define cheri_is_invalid(x) (!__builtin_cheri_tag_get(x))
#define cheri_is_equal_exact(x, y) __builtin_cheri_equal_exact((x), (y))
#define cheri_bounds_set(x, y) __builtin_cheri_bounds_set((x), (y))
#define cheri_bounds_set_exact(x, y) __builtin_cheri_bounds_set_exact((x), (y))

typedef long cheri_otype_t;
#define CHERI_OTYPE_UNSEALED ((cheri_otype_t)0)
#define CHERI_OTYPE_SENTRY ((cheri_otype_t)1)
#define cheri_type_get(x) __builtin_cheri_type_get(x)
#define cheri_is_sealed(x) __builtin_cheri_sealed_get(x)
#define cheri_is_sentry(x) (__builtin_cheri_type_get(x) == CHERI_OTYPE_SENTRY)
#define cheri_is_unsealed(x) (!__builtin_cheri_sealed_get(x))

typedef enum {
  CHERI_PERM_WRITE = 1 << 0,
  CHERI_PERM_LOAD_MUTABLE = 1 << 1,
  CHERI_PERM_CAP = 1 << 5,
  CHERI_PERM_SYSTEM_REGS = 1 << 16,
  CHERI_PERM_EXECUTE = 1 << 17,
  CHERI_PERM_READ = 1 << 18
} cheri_perms_t;
#define cheri_perms_get(x) ((cheri_perms_t)(__builtin_cheri_perms_get(x)))
#define cheri_perms_and(x, y) __builtin_cheri_perms_and((x), (__SIZE_TYPE__)(y))
#define cheri_perms_clear(x, y) \
  __builtin_cheri_perms_and((x), ~(__SIZE_TYPE__)(y))

#endif
