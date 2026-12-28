/* Nothing can be done when a static variable is initialised. */
static int numbers[4];
int length(void);

void initialise(int n) {
    typedef int (*rows)[n++];
    static int (*valid)[] = (int (*)[n])numbers;
    static int (*earlier)[] = (rows)numbers;
    static int (*unevaluated)[] = (int (*)[n * sizeof length()])numbers;
    static int (*step)[] = (int (*)[n++])numbers;
    static int (*call)[] = (int (*)[length()])numbers;
    static int (*inner)[] = (int (*)[sizeof(int[n = 2])])numbers;
}
