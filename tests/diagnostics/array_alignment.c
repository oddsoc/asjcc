/* The elements of the last one wouldn't all be aligned. */
typedef struct { char c[3]; } three, four __attribute__((aligned(4)));
three a[2];
four *b[2];
four c[2];
