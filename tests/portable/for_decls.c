/* Checks declarations in for loops. Returns the number of the failed check. */
struct pair {
    int a;
    int b;
};

int main(void) {
    int i = 100;
    int sum = 0;
    int data[4] = {1, 2, 3, 4};

    for (int i = 0, j = 9; i < j; i++, j--)
        sum += j - i;
    if (sum != 25) return 1;
    if (i != 100) return 2;

    /* later declarations can use earlier ones */
    sum = 0;
    for (int n = 4, *p = data, *end = p + n; p < end; p++)
        sum += *p;
    if (sum != 10) return 3;

    sum = 0;
    for (int a[2] = {1, 2}, k, m = 3; m > 0; m--) {
        k = a[0] + a[1];
        sum += k;
    }
    if (sum != 9) return 4;

    sum = 0;
    for (struct pair p = {1, 2}, q = {3, 4}; p.a < q.b; p.a++)
        sum += q.a;
    if (sum != 9) return 5;

    /* the body can shadow the declarations */
    sum = 0;
    for (int x = 0, y = 3; x < y; x++) {
        int y = 10;
        if (x == 1) continue;
        sum += y;
    }
    if (sum != 20) return 6;

    sum = 0;
    for (int x = 0, y = 2; x < y; x++)
        for (int x = 0, y = 3; x < y; x++)
            sum++;
    if (sum != 6) return 7;

    for (int x = 0, y = 0;; x++, y += 2)
        if (x == 5) {
            sum = y;
            break;
        }
    if (sum != 10) return 8;

    for (int x = 3; x < 4; x++)
        sum = x;
    if (sum != 3) return 9;

    return 0;
}
