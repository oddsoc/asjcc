#undef assert
#define static_assert _Static_assert

void exit(int status);

#ifdef NDEBUG
#define assert(value) ((void)0)
#else
#define assert(value) ((value) ? (void)0 : exit(63))
#endif
