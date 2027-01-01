/* Statements in expressions are an extension. */
int warned(int n) {
    return ({ n++; n; });
}

int not_warned(int n) {
    return __extension__ ({ n++; n; });
}
