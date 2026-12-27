/* Checks repeated declarations of the same thing. Returns the number of the
 * failed check. */
extern int list[];
int first(void) { return list[0]; }
int list[3] = {4, 5, 6};
extern int list[];

int sized[5];
int sized[];
int tentative[];
int tentative[2];
int single[];
extern const char *const names[];
const char *const names[] = {"a", "bc"};
extern int grid[][3];
int grid[2][3] = {{1, 2, 3}, {4, 5, 6}};
extern int (*row)[];
int (*row)[3] = &grid[1];
int count = sizeof(list) / sizeof(list[0]);
int copy[sizeof(list) / sizeof(*list)];

int sum(int (*values)[], int n);
int sum(int (*values)[3], int n) {
    int total = 0;
    for (int i = 0; i < n; i++)
        total += (*values)[i];
    return total;
}
int sum(int (*)[], int);

int total(const int *values, int n);
int total(const int values[], const int n) {
    return n ? *values + total(values + 1, n - 1) : 0;
}

int local(void) {
    extern int late[];
    return late[1];
}
int late[2] = {7, 8};

int main(void) {
    if (first() != 4 || sizeof(list) != 12) return 1;
    if (sizeof(sized) != 20 || sized[4]) return 2;
    if (sizeof(tentative) != 8 || tentative[1]) return 3;
    single[0] = 3;
    if (single[0] != 3 || sized[0] || tentative[0]) return 4;
    if (sizeof(names) != 2 * sizeof(void *) || names[1][1] != 'c') return 5;
    if (sizeof(grid) != 24 || grid[1][0] != 4) return 6;
    if (sizeof(*row) != 12 || (*row)[2] != 6) return 7;
    if (count != 3 || sizeof(copy) != 12) return 8;
    if (sum(&list, 3) != 15 || sum(row, 2) != 9) return 9;
    if (total(list, 3) != 15 || local() != 8) return 10;

    int (*any)[] = &list;
    if ((*any)[1] != 5 || any != &list) return 11;
    if (sizeof(*(1 ? any : &list)) != 12) return 12;
    {
        extern int list[];
        if (sizeof(list) != 12) return 13;
    }
    return 0;
}
