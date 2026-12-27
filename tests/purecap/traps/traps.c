/* Goes outside something, in the way which CASE is for. None of these should
   get as far as returning. */

#include <stdlib.h>
#include <string.h>

int global[4], after[4];
static int hidden[4];
_Thread_local int per_thread[4];
volatile int four = 4;
volatile int sink;

struct big { int numbers[20]; };

static int past_param(struct big big, int i) { return big.numbers[i]; }

static struct big result(int i) {
    struct big big = {0};
    big.numbers[i] = 1;
    return big;
}

static int *stack_pointer(int *ptr) { return ptr + four; }

int main(void) {
    int before[4] = {0}, array[4] = {0}, other[4] = {0};
    int one = 0;
    int *heap = malloc(sizeof(int[4]));
    struct big big = {0};
    char *string = "text";

    /* None of these are outside anything. */
    sink = array[four - 1] + global[four - 1] + heap[four - 1]
        + string[four] + before[0] + other[0] + after[0];

#if CASE == 1
    sink = array[four];
#elif CASE == 2
    array[four] = 1;
#elif CASE == 3
    sink = global[four];
#elif CASE == 4
    global[-four / 4] = 1;
#elif CASE == 5
    sink = hidden[four];
#elif CASE == 6
    sink = per_thread[four];
#elif CASE == 7
    sink = heap[four];
#elif CASE == 8
    sink = string[four + 1];
#elif CASE == 9
    sink = *stack_pointer(array);
#elif CASE == 10
    sink = past_param(big, four * 5);
#elif CASE == 11
    sink = result(four * 5).numbers[0];
#elif CASE == 12
    sink = array[4];
#elif CASE == 13
    sink = *(long *)&one;
#elif CASE == 14
    sink = *(int *)(long)array;
#elif CASE == 15
    sink = *(int *)0;
#elif CASE == 16
    memset(array, 0, sizeof array + 1);
#elif CASE == 17
    sink = ((int (*)(void))(long)main)();
#elif CASE == 18
    ((int *)main)[0] = 0;
#elif CASE == 19
    sink = (&one)[four];
#elif CASE == 20
    sink = (&four)[1];
#endif
    return 0;
}
