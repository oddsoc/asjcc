/* Leaving the scope of a variable-length array is fine, but not jumping into it. */
int leaves(int n) {
again:;
    int list[n];
    list[0] = n;
    if (--n) goto again;
    goto end;
end:
    return list[0];
}
int enters(int n) {
    switch (n) {
        case 0: return 0;
            int list[n];
        default: return list[0] = n;
    }
}
