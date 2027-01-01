/* Names for the assembler and linker. Returns the number of the failed check. */
int first(int n) __asm__("real_first");
int real_first(int n);
int first(int n) { return n + 1; }

extern int count __asm("real_" "count");
int count = 3;
extern int real_count;

int second(int n) __asm__("real_second") __attribute__((noinline));
extern int real_second(int n);
int (*pointer)(int) = second;
int second(int n) { return n * 2; }

static int hidden(int n) __asm__("hidden_name");
static int hidden(int n) { return n ? n + hidden(n - 1) : 0; }

int main(void) {
    if (first(1) != 2 || real_first(2) != 3) return 1;
    if (real_count != 3) return 2;
    if (real_second(4) != 8 || pointer != real_second) return 3;
    {
        extern int first(int);
        extern int count;
        if (first(5) != 6 || count != 3) return 4;
    }
    if (hidden(4) != 10) return 5;
    return 0;
}
