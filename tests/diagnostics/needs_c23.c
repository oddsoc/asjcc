/* Checks the errors for what needs C23. There's one on each marked line. */
struct point { int x, y; };

int empty[2] = {}; /* here */
struct point points[2] = {{1, 2}, {}}; /* here */
int count = {}; /* here */
int five = {5};

int second(int, int b) { /* here */
    return b;
}

int labels(int n) {
    switch (n) {
    case 1:
        int x = 3; /* here */
        n = x;
        break;
    default:
    } /* here */
    goto end;
end:
} /* here */

int main(void) { return labels(second(count, five)); }
