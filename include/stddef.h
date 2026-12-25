/* The C library can ask for just some of these, by defining __need_size_t and
 * so on first. */
#if !defined(__need_size_t) && !defined(__need_ptrdiff_t) && \
    !defined(__need_wchar_t) && !defined(__need_wint_t) && \
    !defined(__need_NULL)

#define __need_size_t
#define __need_ptrdiff_t
#define __need_wchar_t
#define __need_NULL

#ifndef __ASJCC_STDDEF_H
#define __ASJCC_STDDEF_H

typedef struct {
    long long __ll;
    long double __ld;
} max_align_t;

#define offsetof(type, member) __builtin_offsetof(type, member)

#endif
#endif

#ifdef __need_size_t
typedef unsigned long size_t;
#undef __need_size_t
#endif

#ifdef __need_ptrdiff_t
typedef long ptrdiff_t;
#undef __need_ptrdiff_t
#endif

#ifdef __need_wchar_t
typedef int wchar_t;
#undef __need_wchar_t
#endif

#ifdef __need_wint_t
typedef unsigned int wint_t;
#undef __need_wint_t
#endif

#ifdef __need_NULL
#undef NULL
#define NULL ((void *)0)
#undef __need_NULL
#endif
