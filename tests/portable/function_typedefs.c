/* A function can use the typedef of another function without being one of them. */
typedef int Operation(int, int);

static int add(int a, int b) { return a + b; }
static int subtract(int a, int b) { return a - b; }

Operation *choose(int is_add) { return is_add ? add : subtract; }

static Operation **choose_place(Operation **places, int n) { return places + n; }

Operation *old_style(is_add)
int is_add;
{
    return choose(!is_add);
}

/* These are declared by the typedef itself, and one is in a list with others. */
Operation multiply, *pointer, *choose_other(Operation *);
int multiply(int a, int b) { return a * b; }
Operation *choose_other(Operation *not) { return not == add ? multiply : add; }

int main(void) {
    Operation *places[] = {add, subtract, multiply};
    if (choose(1)(5, 3) != 8 || choose(0)(5, 3) != 2) return 1;
    if ((*choose_place(places, 2))(5, 3) != 15) return 2;
    if (old_style(1)(5, 3) != 2) return 3;
    pointer = choose_other(add);
    return pointer(5, 3) == 15 && choose_other(pointer) == add ? 0 : 4;
}
