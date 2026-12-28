/* Complex numbers don't have an order. */
int compare(double _Complex z) {
    return z == 1 || z < 1;
}
