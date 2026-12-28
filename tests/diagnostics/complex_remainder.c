/* There's no remainder without integers. */
double _Complex remainder(double _Complex z) {
    return z / 2 + z % 2;
}
