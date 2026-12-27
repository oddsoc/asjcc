/* Checks constant expressions which are null pointers. Returns the number of the
   failed check. */

enum { ZERO };

int x;
int *assigned = 1 - 1;
void *converted = (void *)(sizeof(int) - 4);

_Static_assert(sizeof(*(1 ? &x : (void *)(2 - 2))) == sizeof(int), "");

int is_set(int *p) { return p != 0; }
int *returned(void) { return 3 - 3; }
int *choose(int n) { return n ? &x : 5 - 5; }
int *choose_enum(int n) { return n ? ZERO : &x; }

int main(void) {
    int *p = &x;
    int (*function)(void) = 1 ? 0 : 1;

    if (assigned || converted || function) return 1;
    if (is_set(4 - 4) || is_set('\0') || is_set((void *)(1 - 1))) return 2;
    if (returned()) return 3;
    if (choose(0) || choose(1) != p) return 4;
    if (choose_enum(1) || choose_enum(0) != p) return 5;
    if (p == (1 - 1) || !((1 - 1) != p)) return 6;
    p = !1;
    return p ? 7 : 0;
}
