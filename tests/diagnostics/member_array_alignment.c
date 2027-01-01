/* The elements of the last member wouldn't all be aligned. */
typedef struct tagged { long l; } wide __attribute__((aligned(16)));
struct holder {
    struct tagged a[2];
    wide *b[2];
    wide c[2];
};
