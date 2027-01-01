/* C17 only allows values which fit in an int. */
enum flags { LOW = 1, HIGH = 1u << 31, HIGHER };
enum { LAST = 0x7fffffff, AFTER };
