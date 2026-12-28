/* Only lengths which can both vary could be the same. */
void function(int n) {
    typedef void Same(int (*)[n]);
    typedef void Same(int (*)[*]);
    typedef void Same(int (*)[1]);
}
