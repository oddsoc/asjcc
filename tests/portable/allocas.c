/* Memory from the stack which lasts until the function returns. Returns the
   number of the failed check. */
struct node { struct node *next; int value; };

static int calls;

unsigned long long size(int n) {
    calls++;
    return n;
}

int sum(const char *p, int n) {
    int total = 0;
    while (n--) total += *p++;
    return total;
}

/* everything from the loop is still there after it */
int list(int n) {
    struct node *first = 0;
    for (int i = 1; i <= n; i++) {
        struct node *node = __builtin_alloca(sizeof(struct node));
        node->next = first;
        node->value = i;
        first = node;
    }
    int total = 0;
    for (; first; first = first->next) total = total * 10 + first->value;
    return total;
}

int fill(int n) {
    char *a = __builtin_alloca(size(n));
    char before[8] = {1, 1, 1, 1, 1, 1, 1, 1};
    char *b = __builtin_alloca(n);
    for (int i = 0; i < n; i++) a[i] = 1, b[i] = 2;
    if ((unsigned long long)a % 16 || (unsigned long long)b % 16) return -1;
    return sum(a, n) + sum(b, n) + sum(before, 8);
}

/* some of these are passed on the stack */
int many(int a, int b, int c, int d, int e, int f, int g, int h, int i, char *p,
         int j) {
    p[0] = p[99] = 5;
    return a + b + c + d + e + f + g + h + i * 10 + j * 100 + p[0] + p[99];
}

int call(int n) {
    char *kept = __builtin_alloca(16);
    kept[15] = n;
    int result = many(1, 1, 1, 1, 1, 1, 1, 1, 2, __builtin_alloca(100), 3);
    return result + kept[15];
}

int calls_in_loop(int n) {
    int total = 0;
    while (n--) total += call(1);
    return total;
}

/* leaving the scope of a variable-length array doesn't free what's from before */
int with_array(int n) {
    char *p = __builtin_alloca(n);
    p[0] = p[n - 1] = 3;
    for (int i = 0; i < 10; i++) {
        char array[n * 1000];
        char *q = __builtin_alloca(1000);
        array[0] = array[n * 1000 - 1] = q[0] = q[999] = 4;
    }
    return p[0] + p[n - 1];
}

int main(void) {
    if (list(5) != 54321) return 1;
    if (fill(100) != 308) return 2;
    if (calls != 1) return 3;
    if (fill(1) != 11 || fill(5001) != 15011) return 4;
    if (call(7) != 345) return 5;
    if (calls_in_loop(1000) != 339000) return 6;
    if (with_array(20) != 6) return 7;
    return 0;
}
