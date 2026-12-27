/* Checks qualifiers in the brackets of array parameters, and the other
 * spellings of keywords. Returns the number of the failed check. */
int sum(int n, const int a[restrict]);
int sum(int n, const int a[restrict static 1]) {
    int total = 0;
    while (n--) total += *a++;
    return total;
}
int first(int a[const]) { return a[0]++; }
int corner(int a[static const 2][3]) { return a[1][2] + sizeof a[0]; }
int unnamed(int [static 2], char *[__restrict]);
int unnamed(int a[2], char **b) { return a[1] + **b; }

__extension__ typedef __signed__ long long big;
__const int three = 3;
__volatile__ __signed char small = -3;

int main(void) {
    int a[2][3] = {{1, 2, 3}, {4, 5, 6}};
    char c = 'a', *p = &c;
    if (sum(3, a[1]) != 15) return 1;
    if (first(a[0]) != 1 || a[0][0] != 2) return 2;
    if (corner(a) != 6 + 3 * sizeof(int)) return 3;
    if (unnamed(a[0], &p) != 2 + 'a') return 4;
    if (sizeof(big) != 8 || (big)-1 > 0 || __extension__ 5 != 5) return 5;
    if (three + small) return 6;
    return 0;
}
