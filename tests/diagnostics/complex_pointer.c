/* These can't be converted to pointers, or from them. */
void *pointer(double _Complex z) {
    return (void *)z;
}
