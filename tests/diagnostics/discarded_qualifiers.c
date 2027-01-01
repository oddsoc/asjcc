/* Other compilers only warn about these, and some programs rely on that. */
char *find(const char *s) {
    char *p = s;
    const char *same = s;
    return same ? s : p;
}

void fill(int *p);
void call(const int *p, volatile int *q) {
    fill(p);
    fill((int *)p);
    p = q;
}

char *own_name(void) {
    return __func__;
}
