/* Only the last of these is an error. */
int max = 2147483647;
int sum = 2147483647 + 1;
int negated = -(-2147483647 - 1);
int converted = (int)1e10;
unsigned wrapped = 4294967295u + 1;
int shifted = 1 << 31;
int narrowed = (signed char)300;
enum { TWICE = 2147483647 * 2 };

/* None of these are evaluated. */
int chosen = 1 ? 0 : 2147483647 + 1;
int skipped = 0 && (2147483647 + 1) * 0;
int size = sizeof(2147483647 + 1);

/* These are shifted by a negative amount, or by all of their bits. */
int shifts[] = {1 << 31 >> 31, 0 << 32, 0 >> -1, 1 ? 2 : 1 << 40};
long wide_shifts[] = {1L << 62, 1L << 64};

/* An overflow isn't a null pointer. */
void *pointer = 0 * (2147483647 + 1);
