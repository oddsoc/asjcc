/* An initialiser which is replaced still has to be valid. */
int f(void);
int list[] = {f(), [0] = 2};
