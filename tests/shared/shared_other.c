/* The library which shared.c uses. */
#include <math.h>
#include <stdio.h>

struct pair { int first; double second; };

int counter = 5;
int replaced = 1;
int numbers[4] = {1, 2, 3, 4};
struct pair pair = {6, 7.5};
int *into_numbers = &numbers[2];
static int hidden = 10;
static int *into_hidden = &hidden;
_Thread_local int per_thread = 20;

int replaced_function(void) { return 1; }
static int hidden_function(int n) { return n + hidden; }

int (*table[])(void) = {replaced_function};

int count(void) { return ++counter; }
int get_replaced(void) { return replaced; }
int call_replaced(void) { return replaced_function(); }
int call_table(void) { return table[0](); }
int (*address_of_replaced(void))(void) { return replaced_function; }
int *address_of_counter(void) { return &counter; }
double (*address_of_sqrt(void))(double) { return sqrt; }
int next_per_thread(void) { return ++per_thread; }

int use_hidden(int n) {
    int (*function)(int) = hidden_function;
    *into_hidden += 1;
    return function(n);
}

int sum(int n) {
    int total = 0;
    for (int i = 0; i < n; i++) total += numbers[i];
    return total + *into_numbers;
}

/* Some of these are passed on the stack. */
int many(int a, int b, int c, int d, int e, int f, int g, int h) {
    return a + b * 2 + c * 3 + d * 4 + e * 5 + f * 6 + g * 7 + h * 8;
}
int pass_globals(void) {
    return many(numbers[0], counter, numbers[1], pair.first, numbers[2],
        replaced, numbers[3], counter);
}

struct pair swap_pair(struct pair with) {
    struct pair old = pair;
    pair = with;
    return old;
}

int choose(int n) {
    switch (n) {
    case 1: return numbers[0];
    case 2: return numbers[3];
    case 3: return counter;
    case 4: return pair.first;
    case 5: return hidden;
    default: return stdout != 0;
    }
}
