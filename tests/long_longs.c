/* Checks that long long is a different type from long, although it's the same
 * size. Returns the number of the failed check. */
#define KIND(x) _Generic((x), int: 1, unsigned: 2, long: 3, \
    unsigned long: 4, long long: 5, unsigned long long: 6, default: 0)

int main(void) {
    int i = 1;
    unsigned u = 1;
    long l = 1;
    unsigned long ul = 1;
    long long ll = 1;
    unsigned long long ull = 1;

    if (KIND(1LL) != 5 || KIND(1ULL) != 6 || KIND(-1LL) != 5) return 1;
    if (KIND(0xffffffffffffffffLL) != 6 || KIND(1LL << 2) != 5) return 2;
    if (KIND(ll + 1) != 5 || KIND(u * ll) != 5 || KIND(l | ll) != 5) return 3;
    if (KIND(ul + ll) != 6 || KIND(ll - ul) != 6) return 4;
    if (KIND(ull + l) != 6 || KIND(ul + ull) != 6 || KIND(ull / ll) != 6) return 5;
    if (KIND(l + ul) != 4 || KIND(l + u) != 3 || KIND(i + u) != 2) return 6;
    if (KIND(u ? ll : l) != 5 || KIND(1 ? ul : ll) != 6) return 7;
    if (-1LL < ul || (ll - 2 < ul) || (u - 2) + ll != 0x100000000) return 8;
    return 0;
}
