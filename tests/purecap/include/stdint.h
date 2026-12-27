#pragma once
typedef signed char int8_t;
typedef short int16_t;
typedef int int32_t;
typedef long int64_t;
typedef unsigned char uint8_t;
typedef unsigned short uint16_t;
typedef unsigned uint32_t;
typedef unsigned long uint64_t;

/* These can only hold an address, so can't be made back into a pointer which
 * works. */
typedef long intptr_t;
typedef unsigned long uintptr_t;
