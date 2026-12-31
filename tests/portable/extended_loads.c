/* Small values which are extended when they're loaded. Some are needed at their own
 * size as well, or are changed after that. */

static unsigned char bytes[] = {0, 1, 127, 128, 200, 255};
static signed char signed_bytes[] = {0, 1, 127, -128, -56, -1};
static unsigned short shorts[] = {0, 255, 32767, 32768, 65535};
static short signed_shorts[] = {0, 255, 32767, -32768, -1};
static unsigned ints[] = {0, 1, 2147483647, 2147483648u, 4294967295u};
static int signed_ints[] = {0, 1, 2147483647, -2147483647 - 1, -1};

static int same(int n) { return n; }
static int (*volatile function)(int) = same;

static int across_call(const unsigned char *p) {
    int n = p[4];
    if (n <= p[5]) return function(n) + n;
    return 0;
}

static int both_sizes(const unsigned char *p, unsigned char *copy) {
    unsigned char byte = *p;
    int whole = byte;
    *copy = byte;
    byte++;
    return whole * 1000 + byte;
}

static int both_signed(const signed char *p, signed char *copy) {
    signed char byte = *p;
    long whole = byte;
    function(0);
    *copy = byte;
    byte--;
    return (int)(whole * 1000 + byte);
}

/* The pointer isn't needed after the load, so the value can go in its place. */
static long in_place(const void *p, int kind) {
    switch (kind) {
    case 0: return *(const unsigned char *)p;
    case 1: return *(const signed char *)p;
    case 2: return *(const unsigned short *)p;
    case 3: return *(const short *)p;
    case 4: return *(const unsigned *)p;
    default: return *(const int *)p;
    }
}

/* There are too many of these for them all to be in registers. */
static int many(const unsigned char *p) {
    int a = p[0], b = p[1], c = p[2], d = p[3], e = p[4], f = p[5];
    int g = p[5], h = p[4], i = p[3], j = p[2];
    function(0);
    return a + b * 2 + c * 3 + d * 4 + e * 5 + f * 6 + g * 7 + h * 8 + i * 9
        + j * 10;
}

static int in_loop(const unsigned char *p, int n) {
    unsigned char last = 7;
    int total = 0;
    for (int i = 0; i < n; i++) {
        total += last;
        last = p[i];
        total += last << 8;
    }
    return total + last;
}

int main(void) {
    unsigned char byte;
    signed char signed_byte;

    if (across_call(bytes) != 400) return 1;
    if (both_sizes(bytes + 5, &byte) != 255000 || byte != 255) return 2;
    if (both_sizes(bytes + 3, &byte) != 128129 || byte != 128) return 3;
    if (both_signed(signed_bytes + 3, &signed_byte) != -127873) return 4;
    if (signed_byte != -128) return 5;
    if (in_place(bytes + 4, 0) != 200) return 6;
    if (in_place(signed_bytes + 4, 1) != -56) return 7;
    if (in_place(shorts + 3, 2) != 32768) return 8;
    if (in_place(signed_shorts + 3, 3) != -32768) return 9;
    if (in_place(ints + 4, 4) != (long)4294967295u) return 10;
    if (in_place(signed_ints + 3, 5) != -2147483647L - 1) return 11;
    if (many(bytes) != 9232) return 12;
    if (in_loop(bytes, 6) != 182734) return 13;
    return 0;
}
