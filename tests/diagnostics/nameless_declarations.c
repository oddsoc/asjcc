/* Without a name, only a tag or enumerators can be declared. */
int;
typedef int number;
number;
struct { int a; };
enum kind { FIRST };
enum kind;

/* There's no variable for the rest of these to be about. */
const struct qualified;
static struct stored { int a; };
typedef enum { SECOND };
_Alignas(8) struct aligned;

/* These don't declare the tag again, so it's still the outer one. */
struct outer { int a; };
int use_outer(void) {
    const struct outer;
    struct outer it = {1};
    return it.a;
}

/* There's nothing wrong with these. */
struct outer;
struct later;
enum { THIRD };
int hide_outer(void) {
    struct outer;
    struct outer { int b; } it = {1};
    return it.b;
}
