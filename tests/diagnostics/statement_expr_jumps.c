/* Nothing can jump into an expression, but it can jump out or inside itself. */
int jump_out(int n) {
    n += __extension__ ({
    again:
        if (n > 5) goto out;
        if (n++ < 3) goto again;
        n;
    });
out:
    return n;
}

int jump_into(int n) {
    if (n) goto inside;
    return __extension__ ({
    inside:
        n++;
        n;
    });
}
