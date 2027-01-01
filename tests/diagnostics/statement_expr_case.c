/* The switch isn't in the expression. */
int choose(int n) {
    switch (n) {
    default:
        return __extension__ ({ case 1: n++; n; });
    }
}
