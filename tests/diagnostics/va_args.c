/* __VA_ARGS__ stands for the arguments of a variadic macro, so means nothing here. */
#define object __VA_ARGS__
#define function(x) x __VA_ARGS__
#define parameter(__VA_ARGS__) 1
#define __VA_ARGS__ 1
#undef __VA_ARGS__
#ifdef __VA_ARGS__
#endif
#if defined(__VA_ARGS__)
#endif
int __VA_ARGS__;

/* There's nothing wrong with these. */
#define all(...) __VA_ARGS__
#define rest(first, ...) #__VA_ARGS__
int numbers[] = {all(1, 2)};
char *text = rest(1, 2, 3);
#if 0
__VA_ARGS__
#endif
