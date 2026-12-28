#include <stdalign.h>
#include <stdio.h>

#define SQUARE(x) ((x) * (x))

enum colour { RED, GREEN = 5, BLUE = -1 };

typedef struct {
    int x, y;
} Point;

struct node {
    struct node *next;
    Point at;
    unsigned low : 3;
    int high : 7;
    const char *name;
};

union number {
    long whole;
    double real;
};

typedef int (*Callback)(int, const char *);

int total = 7;
static double ratio = 0.5;
_Thread_local int per_thread = 11;
short grid[2][3] = {{1, 2, 3}, {4, 5, 6}};

static int leaf(int n, const char *text) {
    int doubled = n * 2; // leaf
    return doubled + text[0];
}

int sum(int n) {
    static int calls = 3;
    static int unused;
    int result = 0;
    for (int i = 0; i < n; i++) {
        int n = SQUARE(i);
        result += n; // shadow
    }
    calls++;
    return result; // result
}

int loop(int n) {
    while (n > 0) {
        n--;
    }
    return n;
}

int aligned(int n) {
    alignas(64) char buffer[64] = "aligned";
    int extra = n + 1;
    return leaf(extra, buffer);
}

int many(int a, int b, int c, int d, int e, int f, int g, struct node big) {
    return a + b + c + d + e + f + g + big.high; // many
}

int varying(int n) {
    int grid[2][n], list[n];
    for (int i = 0; i < n; i++) grid[0][i] = grid[1][i] = list[i] = i * n;
    return grid[1][1] + list[n - 1]; // varying
}

int complex_numbers(void) {
    double _Complex z = __builtin_complex(1.5, -2.0);
    float _Complex narrow = z;
    long double _Complex wide = -z;
    return z == narrow && wide != z; // complex
}

int main(void) {
    enum colour colour = GREEN;
    struct node node = {0, {3, -4}, 5, -6, "first"};
    union number number;
    Callback callback = leaf;
    float half = 0.5f;
    long double wide = 1.25L;
    unsigned char byte = 'A';
    node.next = &node;
    number.real = 2.5;
    total += callback(total, node.name); // locals
    total += sum(4);
    total += aligned(20);
    total += many(1, 2, 3, 4, 5, 6, 7, node);
    total += loop(3);
    total += varying(3);
    total += complex_numbers();
    printf("%d %d %g %g %d\n", total, colour, half, (double)wide, byte);
    return per_thread + ratio + number.whole == 0;
}
