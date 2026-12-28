/* A length which isn't a constant in standard C can still be fixed if it's needed. */
void function(void) {
    int fixed[(int)+2.0] = {1, 2};
    int inner[2][(int)+2.0] = {{1}, {2}};
    int *literal = (int[(int)+2.0]){1, 2};
    int variable[(int)+2.0];
}
