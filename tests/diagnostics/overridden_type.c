struct pair { int a, b; };

/* The types are checked too, even though only the last one is used. */
void function(struct pair p) {
    struct pair q = {.a = p, .a = 2};
}
