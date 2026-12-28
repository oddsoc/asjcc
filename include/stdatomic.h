#ifndef __ASJCC_STDATOMIC_H
#define __ASJCC_STDATOMIC_H

typedef enum memory_order {
    memory_order_relaxed = __ATOMIC_RELAXED,
    memory_order_consume = __ATOMIC_CONSUME,
    memory_order_acquire = __ATOMIC_ACQUIRE,
    memory_order_release = __ATOMIC_RELEASE,
    memory_order_acq_rel = __ATOMIC_ACQ_REL,
    memory_order_seq_cst = __ATOMIC_SEQ_CST
} memory_order;

typedef _Atomic _Bool atomic_bool;
typedef _Atomic char atomic_char;
typedef _Atomic signed char atomic_schar;
typedef _Atomic unsigned char atomic_uchar;
typedef _Atomic short atomic_short;
typedef _Atomic unsigned short atomic_ushort;
typedef _Atomic int atomic_int;
typedef _Atomic unsigned atomic_uint;
typedef _Atomic long atomic_long;
typedef _Atomic unsigned long atomic_ulong;
typedef _Atomic long long atomic_llong;
typedef _Atomic unsigned long long atomic_ullong;
typedef _Atomic __CHAR16_TYPE__ atomic_char16_t;
typedef _Atomic __CHAR32_TYPE__ atomic_char32_t;
typedef _Atomic __WCHAR_TYPE__ atomic_wchar_t;

typedef _Atomic __INT8_TYPE__ atomic_int_least8_t;
typedef _Atomic __UINT8_TYPE__ atomic_uint_least8_t;
typedef _Atomic __INT16_TYPE__ atomic_int_least16_t;
typedef _Atomic __UINT16_TYPE__ atomic_uint_least16_t;
typedef _Atomic __INT32_TYPE__ atomic_int_least32_t;
typedef _Atomic __UINT32_TYPE__ atomic_uint_least32_t;
typedef _Atomic __INT64_TYPE__ atomic_int_least64_t;
typedef _Atomic __UINT64_TYPE__ atomic_uint_least64_t;

/* These have the types which the C library gives them. */
#ifdef __FreeBSD__
typedef _Atomic int atomic_int_fast8_t;
typedef _Atomic unsigned atomic_uint_fast8_t;
#else
typedef _Atomic __INT8_TYPE__ atomic_int_fast8_t;
typedef _Atomic __UINT8_TYPE__ atomic_uint_fast8_t;
#endif
#ifdef __linux__
typedef _Atomic long atomic_int_fast16_t;
typedef _Atomic unsigned long atomic_uint_fast16_t;
typedef _Atomic long atomic_int_fast32_t;
typedef _Atomic unsigned long atomic_uint_fast32_t;
#else
typedef _Atomic int atomic_int_fast16_t;
typedef _Atomic unsigned atomic_uint_fast16_t;
typedef _Atomic int atomic_int_fast32_t;
typedef _Atomic unsigned atomic_uint_fast32_t;
#endif
typedef _Atomic __INT64_TYPE__ atomic_int_fast64_t;
typedef _Atomic __UINT64_TYPE__ atomic_uint_fast64_t;

#ifdef __CHERI_PURE_CAPABILITY__
typedef _Atomic __intcap atomic_intptr_t;
typedef _Atomic unsigned __intcap atomic_uintptr_t;
#else
typedef _Atomic __INTPTR_TYPE__ atomic_intptr_t;
typedef _Atomic __UINTPTR_TYPE__ atomic_uintptr_t;
#endif
typedef _Atomic __SIZE_TYPE__ atomic_size_t;
typedef _Atomic __PTRDIFF_TYPE__ atomic_ptrdiff_t;
typedef _Atomic __INTMAX_TYPE__ atomic_intmax_t;
typedef _Atomic __UINTMAX_TYPE__ atomic_uintmax_t;

#define ATOMIC_BOOL_LOCK_FREE 2
#define ATOMIC_CHAR_LOCK_FREE 2
#define ATOMIC_CHAR16_T_LOCK_FREE 2
#define ATOMIC_CHAR32_T_LOCK_FREE 2
#define ATOMIC_WCHAR_T_LOCK_FREE 2
#define ATOMIC_SHORT_LOCK_FREE 2
#define ATOMIC_INT_LOCK_FREE 2
#define ATOMIC_LONG_LOCK_FREE 2
#define ATOMIC_LLONG_LOCK_FREE 2
#define ATOMIC_POINTER_LOCK_FREE 2

#define atomic_is_lock_free(object) \
    __atomic_is_lock_free(sizeof(*(object)), object)

#define ATOMIC_VAR_INIT(value) (value)
#define atomic_init(object, value) \
    __c11_atomic_store(object, value, __ATOMIC_RELAXED)

#define kill_dependency(value) ((void)0, (value))

/* The functions which aren't macros are in libatomic. */
void atomic_thread_fence(memory_order);
void atomic_signal_fence(memory_order);
#define atomic_thread_fence(order) __c11_atomic_thread_fence(order)
#define atomic_signal_fence(order) __c11_atomic_signal_fence(order)

#define atomic_load_explicit(object, order) __c11_atomic_load(object, order)
#define atomic_store_explicit(object, value, order) \
    __c11_atomic_store(object, value, order)
#define atomic_exchange_explicit(object, value, order) \
    __c11_atomic_exchange(object, value, order)
#define atomic_compare_exchange_strong_explicit( \
    object, expected, value, success, failure) \
    __c11_atomic_compare_exchange_strong( \
        object, expected, value, success, failure)
#define atomic_compare_exchange_weak_explicit( \
    object, expected, value, success, failure) \
    __c11_atomic_compare_exchange_strong( \
        object, expected, value, success, failure)
#define atomic_fetch_add_explicit(object, value, order) \
    __c11_atomic_fetch_add(object, value, order)
#define atomic_fetch_sub_explicit(object, value, order) \
    __c11_atomic_fetch_sub(object, value, order)
#define atomic_fetch_and_explicit(object, value, order) \
    __c11_atomic_fetch_and(object, value, order)
#define atomic_fetch_or_explicit(object, value, order) \
    __c11_atomic_fetch_or(object, value, order)
#define atomic_fetch_xor_explicit(object, value, order) \
    __c11_atomic_fetch_xor(object, value, order)

#define atomic_load(object) atomic_load_explicit(object, __ATOMIC_SEQ_CST)
#define atomic_store(object, value) \
    atomic_store_explicit(object, value, __ATOMIC_SEQ_CST)
#define atomic_exchange(object, value) \
    atomic_exchange_explicit(object, value, __ATOMIC_SEQ_CST)
#define atomic_compare_exchange_strong(object, expected, value) \
    atomic_compare_exchange_strong_explicit( \
        object, expected, value, __ATOMIC_SEQ_CST, __ATOMIC_SEQ_CST)
#define atomic_compare_exchange_weak(object, expected, value) \
    atomic_compare_exchange_weak_explicit( \
        object, expected, value, __ATOMIC_SEQ_CST, __ATOMIC_SEQ_CST)
#define atomic_fetch_add(object, value) \
    atomic_fetch_add_explicit(object, value, __ATOMIC_SEQ_CST)
#define atomic_fetch_sub(object, value) \
    atomic_fetch_sub_explicit(object, value, __ATOMIC_SEQ_CST)
#define atomic_fetch_and(object, value) \
    atomic_fetch_and_explicit(object, value, __ATOMIC_SEQ_CST)
#define atomic_fetch_or(object, value) \
    atomic_fetch_or_explicit(object, value, __ATOMIC_SEQ_CST)
#define atomic_fetch_xor(object, value) \
    atomic_fetch_xor_explicit(object, value, __ATOMIC_SEQ_CST)

typedef struct atomic_flag {
    _Atomic _Bool __is_set;
} atomic_flag;

#define ATOMIC_FLAG_INIT { 0 }

_Bool atomic_flag_test_and_set(volatile atomic_flag *);
_Bool atomic_flag_test_and_set_explicit(volatile atomic_flag *, memory_order);
void atomic_flag_clear(volatile atomic_flag *);
void atomic_flag_clear_explicit(volatile atomic_flag *, memory_order);

#define atomic_flag_test_and_set_explicit(flag, order) \
    __c11_atomic_exchange(&(flag)->__is_set, 1, order)
#define atomic_flag_clear_explicit(flag, order) \
    __c11_atomic_store(&(flag)->__is_set, 0, order)
#define atomic_flag_test_and_set(flag) \
    atomic_flag_test_and_set_explicit(flag, __ATOMIC_SEQ_CST)
#define atomic_flag_clear(flag) \
    atomic_flag_clear_explicit(flag, __ATOMIC_SEQ_CST)

#endif
