/* Checks enums. Returns the number of the failed check. */
enum colour { RED, GREEN, BLUE };
enum { FIRST = 5, SECOND, TENTH = FIRST * 2, ELEVENTH, };
enum sign { MINUS = -1, NONE, PLUS };
enum flags {
    BIT0 = 1 << 0,
    BIT3 = 1 << 3,
    BOTH = BIT0 | BIT3,
    LETTER = 'a',
    SIZE = sizeof(long)
};

enum colour global = BLUE;
static enum colour colours[BLUE + 1] = {BLUE, GREEN, RED};
int sized[TENTH];
enum later { LATER } later = LATER;

struct item {
    enum colour colour;
    enum { SMALL = 3, LARGE } size;
};

enum colour next(enum colour colour) {
    return colour == BLUE ? RED : colour + 1;
}

int name(enum colour colour) {
    switch (colour) {
        case RED: return 'r';
        case GREEN: return 'g';
        case BLUE: return 'b';
    }
    return 0;
}

int shadowed(int RED) {
    return RED;
}

int main(void) {
    if (RED != 0 || GREEN != 1 || BLUE != 2) return 1;
    if (FIRST != 5 || SECOND != 6) return 2;
    if (TENTH != 10 || ELEVENTH != 11) return 3;
    if (MINUS != -1 || NONE != 0 || PLUS != 1) return 4;
    if (BOTH != 9 || LETTER != 97 || SIZE != 8) return 5;

    if (global != 2) return 6;
    if (colours[0] != BLUE || colours[2] != RED) return 7;
    if (sizeof(sized) != 40) return 8;
    if (later != 0) return 9;

    if (next(RED) != GREEN || next(BLUE) != RED) return 10;
    if (name(GREEN) != 'g') return 11;
    if (shadowed(42) != 42) return 12;

    /* the type is only signed when it needs to be */
    enum colour colour = -1;
    if (colour < 0) return 13;
    enum sign sign = -1;
    if (sign >= 0) return 14;
    if (sizeof(enum colour) != 4 || sizeof(colour) != 4) return 15;
    if (RED - 1 >= 0) return 16;

    struct item item = {GREEN, LARGE};
    if (item.colour != 1 || item.size != 4) return 17;
    enum colour *p = &item.colour;
    *p = BLUE;
    if (item.colour != 2) return 18;
    if ((enum colour)1.5 != GREEN) return 19;

    /* inner scopes hide outer ones */
    {
        enum colour { BLUE = 50, RED };
        enum colour inner = RED;
        if (inner != 51 || BLUE != 50 || GREEN != 1) return 20;
        int GREEN = 7;
        if (GREEN != 7) return 21;
    }
    if (BLUE != 2 || RED != 0) return 22;

    for (enum colour c = RED; c <= BLUE; c++)
        colours[c] = c;
    if (colours[2] != BLUE) return 23;

    /* one declared in an initialiser, which could be for all of the struct */
    struct pair { int a, b; };
    struct { struct pair pair; int c; } nested = {
        { sizeof(enum { ONE = 1 }), ONE }, 3
    }, flat = { sizeof(enum { TWO = 2 }), TWO, 3 };
    if (nested.pair.b != 1 || flat.pair.b != 2 || flat.c != 3) return 24;

    goto RED;
RED:
    return 0;
}
