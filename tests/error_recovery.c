/* Checks that each mistake gives one error and that the parser carries on after it.
 * The expected errors are in error_recovery.txt. */

struct members { int first; int second third; int fourth; };

struct inside_itself { struct inside_itself first; };

struct inside_itself endless = {1};

int initialiser(int n) {
    int x = ;
    int y = 2, z = q + 1, w = 3;
    return n + x + y + z + w;
}

typedef int number;

int missing_semicolon(int n) {
    n = n + 1 n
    number x = 1;
    return n + x;
}

int headers(int n) {
    if (n > ) { n = 3; } else { n = 4; }
    for (int i = 0; i < ; i++) { n += i; }
    while (n +) n--;
    switch () { case 1: n = 1; break; default: n = 2; }
    do { n = 1 -; } while (n < 2);
    return n;
}

/* A missing name is only reported once in each function. */
int repeated_name(int n) {
    n = missing;
    n = missing + 1;
    return missing;
}

int repeated_name_again(void) { return missing; }

/* Using a variable whose declaration is wrong isn't another mistake. */
unknown global;

int bad_declarations(void) {
    int char local;
    local = 1;
    return local + global;
}

int braces(void) {
    int a[3] = {1, 2, , 3};
    a[0] = {1};
    return a[0] a[1];
}

int unclosed(int n) {
    if (n) {
        n = 2;
    return n;
}

int after_unclosed(int n) { return n; }

static int also_after_unclosed(int n) { return n; }

int last(int n) { return n + ; }
