/* Checks that string constants don't share labels with code. */
int sum(int count, ...) {
    __builtin_va_list args;
    int total = 0;
    __builtin_va_start(args, count);
    while (count--) total += __builtin_va_arg(args, int);
    __builtin_va_end(args);
    return total;
}

int main(void) {
    static const char *names[] = {"a", "b", "c", "d", "e", "f", "g", "h"};
    return sum(3, 1, 2, names[7][0] - 'h') != 3;
}
