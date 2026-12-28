/* The lengths of these aren't constants in standard C, but they have to be fixed for
 * the arrays to be initialised. */
#define TWO ((int)+2.0)
#define FOUR ((int)+4.0)

int sum(const int *list, int n) { return n ? *list + sum(list + 1, n - 1) : 0; }

int main(void) {
    int list[FOUR] = {1, 2, [3] = 4}, rows[2][TWO] = {{1, 2}, {3}};
    char text[FOUR] = "abc";
    if (sum(list, 4) != 7 || sum(rows[0], 4) != 6) return 1;
    if (text[2] != 'c' || text[3] || sizeof text != 4) return 2;
    if (sum((int[FOUR]){5, 6}, 4) != 11) return 3;

    /* Only the array with an initialiser is changed. */
    typedef int Pair[TWO];
    Pair fixed = {7, 8}, variable;
    variable[0] = variable[1] = 1;
    int three[3];
    int (*pointer)[3] = sizeof variable == 8 ? &three : &variable;
    if (sum(fixed, 2) != 15 || pointer != &three) return 4;
    _Static_assert(sizeof fixed == 8, "fixed");
    return 0;
}
