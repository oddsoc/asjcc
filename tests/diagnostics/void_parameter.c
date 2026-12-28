/* The void which means there are no parameters has to be on its own. */
typedef void nothing;
typedef const void constant;
int valid(void), also_valid(nothing), pointer(const void *);
int qualified(const void);
int stored(register void);
int from_typedef(constant);
