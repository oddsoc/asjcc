/* Nothing should come after these directives, other than a comment. */
#include <limits.h> extra
#define A
#ifdef A extra
#else extra
#endif extra
#ifndef A /* This is fine. */
#else // So is this.
#endif
#undef A extra
#line 12 "extra_tokens.c" extra
#pragma once extra

/* These are only checked where they're part of what's being compiled. */
#if 0
#ifdef A extra
#else extra
#endif extra
#else extra
int x;
#endif

#line 0
