/* Checks float. Returns the number of the failed check. */
struct pair { float x, y; };
struct triple { float v[3]; };
struct mixed { float f; int i; double d; };
struct spread { char c; float f; };

float global = 1.5f;
static float third = 1.0 / 3;
float from_int = 7, negative = -0.0f, table[3] = {1, 2.5, 3e1f};
double widened = 0.1f;
int truncated = 9.75f;

float add(float a, float b) { return a + b; }
double mix(float a, double b, int c, float d) { return a * b + c - d; }
struct pair swap(struct pair p) {
    struct pair q = {p.y, p.x};
    return q;
}
struct triple scale(struct triple t, float by) {
    for (int i = 0; i < 3; i++)
        t.v[i] *= by;
    return t;
}
struct mixed bump(struct mixed m) {
    m.f++;
    m.i--;
    m.d /= 2;
    return m;
}
struct spread keep(struct spread s) { return s; }
float many(float a, float b, float c, float d, float e, float f, float g,
           float h, float i, double j, float k) {
    return a + b + c + d + e + f + g + h + i * 10 + j * 100 + k * 1000;
}
unsigned int bits(float f) { return *(unsigned int *)&f; }

int main(void) {
    if (sizeof(float) != 4 || sizeof 1.0f != 4 || sizeof 1.0 != 8) return 1;
    if (sizeof(struct spread) != 8 || sizeof(struct mixed) != 16) return 2;
    if (global != 1.5 || third == 1.0 / 3 || third != 1.0f / 3) return 3;
    if (from_int != 7 || table[1] != 2.5 || table[2] != 30) return 4;
    if (widened == 0.1 || widened != 0.1f || truncated != 9) return 5;
    if (bits(negative) != 0x80000000 || bits(.5F) != 0x3f000000) return 6;
    if (bits(1.e3f) != 0x447a0000 || bits(-1.f) != 0xbf800000) return 7;

    /* the type of an expression decides how precise it is */
    float tenth = 0.1f, fifth = 0.2f;
    if (sizeof(tenth + 1) != 4 || sizeof(tenth + 1.0) != 8) return 8;
    if (sizeof(+tenth) != 4 || sizeof(tenth * 1L) != 4) return 9;
    if (tenth == 0.1 || (double)tenth + fifth == tenth + fifth) return 10;
    float big = 16777216;
    if (big + 1 != big || big + 1.0 == big) return 11;

    /* conversions */
    int i = -7;
    unsigned int u = 4294967295u;
    long l = 9007199791611905;
    unsigned long ul = 18446744073709551615ul;
    unsigned long high = 0x8000008000000001ul;
    signed char c = -3;
    short s = 1234;
    float f = i;
    if (f != -7 || (float)u != 4294967296.0f) return 12;
    if ((float)l != 9007200328482816.0f) return 13;
    if ((float)ul != 18446744073709551616.0f) return 14;
    if ((float)high != 9223373136366403584.0f) return 15;
    if ((float)c != -3 || (float)s != 1234) return 16;
    f = 3000000000.0f;
    if ((unsigned int)f != 3000000000u || (long)f != 3000000000) return 17;
    f = 9223372036854775808.0f;
    if ((unsigned long)f != 9223372036854775808ul) return 18;
    f = -100.9f;
    if ((int)f != -100 || (signed char)f != -100 || (short)f != -100) return 19;
    double d = f;
    if (d == -100.9 || (float)d != f) return 20;

    /* operators */
    f = 3;
    f += 0.5;
    f *= 2;
    f -= 1;
    f /= 4;
    if (f != 1.5f || f++ != 1.5f || --f != 1.5f || -f != -1.5f) return 21;
    if (f < 1.5f || f > 1.5f || !(f <= 1.5f) || !(f >= 1.5f)) return 22;
    float zero = 0;
    if (zero || !f || (zero && f) || !(zero || f)) return 23;
    if (-zero != zero || bits(-zero) != 0x80000000) return 24;
    float nan = zero / zero;
    if (nan == nan || !(nan != nan) || nan < 1 || nan >= 1 || !nan) return 25;
    i = 10;
    i *= 1.25f;
    if (i != 12 || (i ? f : i) != 1.5f) return 26;

    /* functions */
    if (add(1.25f, 2) != 3.25f || mix(1.5f, 2.5, 3, 4.5f) != 2.25) return 27;
    struct pair p = {1.5f, 2.5f};
    p = swap(p);
    if (p.x != 2.5f || p.y != 1.5f) return 28;
    struct triple t = {{1, 2, 3}};
    t = scale(t, 1.5f);
    if (t.v[0] != 1.5f || t.v[1] != 3 || t.v[2] != 4.5f) return 29;
    struct mixed m = {1.5f, 7, 3};
    m = bump(m);
    if (m.f != 2.5f || m.i != 6 || m.d != 1.5) return 30;
    struct spread sp = {'a', 0.25f};
    sp = keep(sp);
    if (sp.c != 'a' || sp.f != 0.25f) return 31;
    if (many(1, 2, 3, 4, 5, 6, 7, 8, 9, 1, 2) != 2226) return 32;
    float (*op)(float, float) = add;
    volatile float v = 2;
    v = op(v, v);
    float *ptr = table;
    if (v != 4 || *++ptr != 2.5f || ptr - table != 1) return 33;
    return 0;
}
