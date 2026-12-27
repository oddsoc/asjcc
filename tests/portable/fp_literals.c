/* Checks floating point constants which start with a zero. */
int main(void) {
    if (09.5 != 9.5 || 0189.25f != 189.25f || 08e1 != 80) return 1;
    if (017.5 != 17.5 || 00.5 != .5 || 0e1 != 0 || 0129.5e-1 != 12.95) return 2;
    return 017 != 15;
}
