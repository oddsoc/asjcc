/* A static pointer to a variable-length array is fine, but not a static array. */
int f(int n) {
    static int (*pointer)[n];
    static int list[n];
    return list[0] + (*pointer)[0];
}
