/* A void pointer can only point to an object, unless there's a cast. */
int function(void);
void take(void *);

void *pointer = function;

int (*convert(void *p, int n))(void) {
    int (*f)(void) = p;
    p = f;
    take(function);
    if (p == f) return p;
    n ? p : f;

    /* These are all fine. */
    p = (void *)function;
    f = (int (*)(void))p;
    f = (void *)0;
    return f == 0 || (void *)f == p ? 0 : f;
}
