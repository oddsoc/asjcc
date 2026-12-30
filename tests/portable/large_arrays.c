/* The first element of an array which is far from the frame pointer. Returns the
   number of the failed check. */
static int sum(const unsigned char *p, int n) {
    int total = 0;
    while (n--) total += p[n];
    return total;
}

int first(int n) {
    unsigned char bytes[70000];
    unsigned char others[70000];
    bytes[0] = n >> 8;
    bytes[1] = n;
    others[0] = n;
    others[69999] = 1;
    return sum(bytes, 2) + sum(others, 1) * 1000 + others[69999];
}

int main(void) {
    if (first(0x102) != 2004) return 1;
    return 0;
}
