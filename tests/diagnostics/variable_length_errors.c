/* Where the length of an array has to be constant, or isn't allowed to be anything. */
int count;
int file_scope[count];

int initialised(int n) {
    int list[n] = {1, 2};
    return list[0];
}
int literal(int n) { return ((int[n]){0})[0]; }
int member(int n) {
    struct { int size, list[n]; } it;
    return it.size;
}
int chosen(int n) { return _Generic(&n, int (*)[n]: 1, default: 2); }
int no_length(int list[static *]);
int case_label(int n) {
    switch (n) case sizeof(int[n]): return 1;
    return 0;
}
