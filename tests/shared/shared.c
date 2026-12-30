/* Uses a shared library. Returns the number of the failed check. With LOAD, the
   library is opened by the program, and otherwise it was linked with it. */
#ifdef LOAD
#include <dlfcn.h>

int main(void) {
    void *library = dlopen(LOAD, RTLD_NOW);
    if (!library) return 1;
    int (*count)(void) = (int (*)(void))dlsym(library, "count");
    int (*call_table)(void) = (int (*)(void))dlsym(library, "call_table");
    int (*next)(void) = (int (*)(void))dlsym(library, "next_per_thread");
    int *counter = dlsym(library, "counter");
    if (!count || !call_table || !next || !counter) return 2;
    if (count() != 6 || *counter != 6) return 3;
    if (call_table() != 1) return 4;
    if (next() != 21 || next() != 22) return 5;
    return 0;
}
#else
#include <math.h>

struct pair { int first; double second; };

extern int counter;
extern int numbers[4];
extern struct pair pair;
extern _Thread_local int per_thread;
int count(void);
int get_replaced(void);
int call_replaced(void);
int call_table(void);
int (*address_of_replaced(void))(void);
int *address_of_counter(void);
double (*address_of_sqrt(void))(double);
int next_per_thread(void);
int use_hidden(int n);
int sum(int n);
int pass_globals(void);
struct pair swap_pair(struct pair with);
int choose(int n);

/* The library has these too, but should use the program's. */
int replaced = 2;
int replaced_function(void) { return 2; }

int main(void) {
    if (count() != 6 || counter != 6) return 1;
    counter = 8;
    if (count() != 9 || address_of_counter() != &counter) return 2;
    if (get_replaced() != 2 || call_replaced() != 2) return 3;
    if (call_table() != 2) return 4;
    if (address_of_replaced() != replaced_function) return 5;
    if (address_of_sqrt() != sqrt || address_of_sqrt()(9) != 3) return 6;
    if (next_per_thread() != 21 || per_thread != 21) return 7;
    if (use_hidden(1) != 12 || use_hidden(1) != 13) return 8;

    numbers[2] = 30;
    if (sum(4) != 67) return 9;
    if (pass_globals() != 1 + 18 + 6 + 24 + 150 + 12 + 28 + 72) return 10;

    struct pair old = swap_pair((struct pair){1, 2.5});
    if (old.first != 6 || old.second != 7.5) return 11;
    if (pair.first != 1 || pair.second != 2.5) return 12;
    if (choose(2) != 4 || choose(3) != 9 || choose(4) != 1) return 13;
    if (choose(5) != 12 || choose(9) != 1) return 14;
    return 0;
}
#endif
