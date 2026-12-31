/* Branches which are guessed to go one way more than the other, so that the blocks
 * are put in a different order. Returns the number of the failed check. */

struct node {
    struct node *next;
    int value;
};

int sum_list(struct node *n) {
    int total = 0;
    if (!n)
        return -1;
    for (; n; n = n->next) {
        if (n->value < 0)
            return -2;
        if (n->value == 1000)
            break;
        total += n->value;
    }
    return total;
}

/* The values are swapped each time round, so leaving SSA form makes copies on the
 * jump back to the start. */
int fib(int n) {
    int a = 0, b = 1;
    while (n-- > 0) {
        int t = a + b;
        a = b;
        b = t;
        if (a > 1000000)
            return -1;
    }
    return a;
}

int nested(int n) {
    int count = 0;
    for (int i = 0; i < n; i++) {
        if (i == 7)
            continue;
        for (int j = 0; j < n; j++) {
            if (j > i)
                break;
            if (i * j == 12)
                goto found;
            count++;
        }
    }
    return count;
found:
    return -count;
}

/* A loop which can be entered in two places. */
int two_ways_in(int n, int start_inside) {
    int i = 0;
    if (start_inside)
        goto inside;
    while (i < n) {
        i += 2;
    inside:
        i++;
    }
    return i;
}

int classify(int c) {
    int kind = 0;
    switch (c) {
    case 'a': case 'e': case 'i': case 'o': case 'u':
        kind = 1;
        break;
    case ' ':
        kind = 2;
        /* fall through */
    case '\t':
        kind += 3;
        break;
    default:
        if (c < 0)
            kind = -1;
        else if (c >= '0' && c <= '9')
            kind = 4;
    }
    return kind;
}

static int calls;

void note(int n) {
    calls += n;
}

/* This runs off the end of the function rather than returning. */
void count_down(int n) {
    while (n > 0) {
        if (n == 3)
            note(100);
        note(1);
        n--;
    }
}

int is_null(int *p, int *q) {
    if (p == q)
        return 2;
    return p == 0;
}

int last_negative(const int *values, int n) {
    int found = -1;
    int i = 0;
    do {
        if (values[i] < 0)
            found = i;
    } while (++i < n);
    return found;
}

/* These have jumps to other jumps, and some which never get anywhere. */
int jumps(int x, int stop) {
    int total = 0;
    if (x == 12345)
        for (;;) {}
    if (x == 12346) {
    here:
        goto there;
    there:
        goto here;
    }
    for (int i = 0; i < 20; i++) {
        if (i == stop)
            break;
        if (i & 1) {
            if (x > 5)
                continue;
            else
                goto next;
        }
        switch (i) {
        case 2: continue;
        case 4: goto next;
        case 6: goto done;
        default: break;
        }
        total += i;
        continue;
    next:
        total += 100;
    }
done:
    return total;
}

int main(void) {
    struct node c = {0, 30}, b = {&c, 20}, a = {&b, 10};
    struct node bad = {&a, -5}, stop = {&a, 1000};
    int values[] = {3, -1, 4, -1, 5, 9};
    int x = 0;

    if (sum_list(&a) != 60)
        return 1;
    if (sum_list(0) != -1)
        return 2;
    if (sum_list(&bad) != -2)
        return 3;
    if (sum_list(&stop) != 0)
        return 4;
    if (fib(10) != 55 || fib(0) != 0)
        return 5;
    if (fib(50) != -1)
        return 6;
    if (nested(3) != 6 || nested(5) != -13)
        return 7;
    if (two_ways_in(10, 0) != 12 || two_ways_in(10, 1) != 10)
        return 8;
    if (two_ways_in(0, 1) != 1)
        return 9;
    if (classify('o') != 1 || classify(' ') != 5 || classify('\t') != 3)
        return 10;
    if (classify('7') != 4 || classify(-3) != -1 || classify('x') != 0)
        return 11;
    count_down(5);
    if (calls != 105)
        return 12;
    if (is_null(&x, &x) != 2 || is_null(0, &x) != 1 || is_null(&x, 0) != 0)
        return 13;
    if (jumps(6, 30) != 100 || jumps(1, 30) != 400 || jumps(1, 3) != 100)
        return 15;
    if (last_negative(values, 6) != 3 || last_negative(values, 1) != -1)
        return 14;
    return 0;
}
