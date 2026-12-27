/* Checks addresses used to initialise static variables. Returns the number of
 * the failed check. */
typedef unsigned long int size;
struct point { int x, y; };
struct line { char name; struct point ends[2]; struct line *next; };
struct method {
    const char *name;
    int (*call)(int x);
    void *data;
};

extern int later;
int one = 1;
int list[4] = {1, 2, 3, 4};
int grid[2][3] = {{1, 2, 3}, {4, 5, 6}};
struct line first;
struct line second = {'s', {{1, 2}, {3, 4}}, &first};
struct line first = {'f', {{5, 6}, {7, 8}}, &second};

int *p_one = &one;
int *p_later = &later;
int *p_list = list;
int *p_elem = &list[2];
int *p_add = list + 1, *p_swapped = 1 + list, *p_index = &1[list];
int *p_sub = &list[3] - 2;
int *p_end = &list[4];
int *p_before = &list[1] - 1;
int (*p_row)[3] = &grid[1];
int *p_cell = &grid[1][2], *p_flat = grid[1];
int *p_member = &second.ends[1].y;
int *p_arrow = &(&second)->ends[0].x;
int *p_deref = &*&one;
const int *const p_const = &list[sizeof(int) - 3];
void *any = &one;
char *bytes = (char *)&list[1] + 4;
const char *tail = "string" + 3, *middle = &"string"[2];
size number = (size)&list[1];
long number_add = (long)list + 8;
size offset = (size)&((struct line *)0)->ends[1];
int small_offset = (int)(size)&((struct line *)0)->next;
char *absolute = (char *)16 + 4;
void *minus_one = (void *)-1;
int *null = 0;
int *chosen = sizeof(int) == 4 ? &one : 0;

int twice(int x) { return x * 2; }
static int thrice(int x);
int (*call)(int) = twice;
int (*const calls[])(int) = {twice, &thrice, *twice, 0};
static const struct method methods[] = {
    {"twice", twice, &one},
    {"thrice", thrice, list + 3},
    {0, 0, 0},
};
const struct method *const last = &methods[2];

int later = 7;
static int thrice(int x) { return x * 3; }

int *counter(void) {
    static int count = 5;
    static int *p = &count;
    static int (*f)(int) = thrice;
    *p = f(*p);
    return p;
}

int main(void) {
    if (*p_one != 1 || *p_later != 7) return 1;
    if (*p_list != 1 || *p_elem != 3) return 2;
    if (*p_add != 2 || p_swapped != p_add || p_index != p_add) return 3;
    if (*p_sub != 2 || p_end - list != 4 || p_before != list) return 4;
    if ((*p_row)[1] != 5 || *p_cell != 6 || *p_flat != 4) return 5;
    if (*p_member != 4 || *p_arrow != 1 || p_deref != &one) return 6;
    if (*p_const != 2 || any != &one || *(int *)bytes != 3) return 7;
    if (*tail != 'i' || *middle != 'r') return 8;
    if (number != (size)&list[1] || number_add != (long)&list[2]) return 9;
#ifndef __CHERI_PURE_CAPABILITY__
    if (*(int *)number != 2 || *(int *)number_add != 3) return 9;
#endif
    if (offset != 12) return 10;
    if (small_offset != (sizeof(void *) == 16 ? 32 : 24)) return 10;
    if ((size)absolute != 20 || (long)minus_one != -1 || null) return 11;
    if (chosen != &one) return 12;
    if (first.next->next != &first || second.next->name != 'f') return 13;
    if (call(4) != 8 || calls[1](4) != 12 || calls[2](4) != 8 || calls[3])
        return 14;

    int total = 0;
    for (const struct method *m = methods; m->name; m++)
        total += m->call(*(int *)m->data) * (m->name[1] == 'w' ? 1 : 100);
    if (total != 1202 || last - methods != 2) return 15;

    static int *local = &list[1];
    static const char *const words[2] = {"a", &"bc"[1]};
    if (*local != 2 || *words[1] != 'c') return 16;
    if (*counter() != 15 || *counter() != 45) return 17;
    return 0;
}
