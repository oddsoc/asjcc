/* Checks the errors for static assertions. There's one on each marked line. */
_Static_assert(1 == 2, "at file scope"); /* here */

struct s {
    int a;
    _Static_assert(sizeof(int) == 8, "in " "a \"struct\""); /* here */
    int b;
};

int n = 1;
_Static_assert(n, "not constant"); /* here */
_Static_assert(1.0, "not an integer"); /* here */
_Static_assert(1); /* here */
_Static_assert(1, 2); /* here */

int main(void) {
    struct s s = {1, 2};
    _Static_assert(0, "in a block"); /* here */
    return s.a + s.b;
}
