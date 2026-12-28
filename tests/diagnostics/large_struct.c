/* Each of these is small enough on its own. */
struct largest { char a[1ul << 62], b[(1ul << 62) - 1]; };
_Static_assert(sizeof(struct largest) == 9223372036854775807, "");
struct too_large {
    char a[1ul << 62], b[1ul << 62];
};
