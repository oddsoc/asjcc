/* Checks integers added to pointers. Returns the number of the failed check. */

char bytes[100];
int ints[20];

char *add_long(long n, char *p) { return n + p; }
char *add_int(int n, char *p) { return n + p; }
int *add_unsigned(unsigned long n, int *p) { return n + p; }
char *move(char *p, char *from, char *to) { return (p - from) + to; }
char *move_from_static(char *p, char *to) { return (p - bytes) + to; }
int element(long n, int *p) { return n[p]; }
int member(long n, struct { int a, b; } *p) { return n[p].b; }

int main(void) {
    for (int i = 0; i < 20; i++) ints[i] = i * 10;

    if (add_long(5, bytes + 1) != bytes + 6) return 1;
    if (add_int(-5, bytes + 9) != bytes + 4) return 2;
    if (add_unsigned(3, ints + 2) != ints + 5) return 3;
    if (move(bytes + 7, bytes + 3, bytes + 50) != bytes + 54) return 4;
    if (move_from_static(bytes + 7, bytes + 50) != bytes + 57) return 5;
    if (element(4, ints + 1) != 50) return 6;
    if (member(2, (void *)ints) != 50) return 7;
    return 0;
}
