/* Structs which are passed in different ways depending on what's in them, and
 * complex numbers, which are mostly passed like structs. */
struct one_float { float x; };
struct floats { float x, y; };
struct doubles { double v[2]; };
struct mixed { double d; short s; };
struct pointer { char *p; float f; };
struct bits { float f; int b : 5; };
struct long_bits { float f; long b : 20; };
struct unnamed { float f; int : 5; };
struct __attribute__((packed)) packed { char c; double d; };
struct bytes { signed char v[11]; };
struct aligned { long double l; };
struct big { long v[3]; };
/* Where this is passed doesn't depend on which of its names is used. */
typedef struct big aligned_big __attribute__((aligned(16)));
union either { double d; long l; };
struct with_complex { float x; float _Complex z; };
struct long_complex { long double _Complex z; };

struct one_float one_float(int n, struct one_float a, int last);
struct floats floats(int n, struct floats a, int last);
struct doubles doubles(int n, struct doubles a, int last);
struct mixed mixed(int n, struct mixed a, int last);
struct pointer pointer(int n, struct pointer a, int last);
struct bits bits(int n, struct bits a, int last);
struct long_bits long_bits(int n, struct long_bits a, int last);
struct unnamed unnamed(int n, struct unnamed a, int last);
struct packed packed(int n, struct packed a, int last);
struct bytes bytes(int n, struct bytes a, int last);
struct aligned aligned(int n, struct aligned a, int last);
struct big big(int n, struct big a, int last);
union either either(int n, union either a, int last);
struct with_complex with_complex(int n, struct with_complex a, int last);
struct long_complex long_complex(int n, struct long_complex a, int last);
float _Complex narrow(int n, float _Complex a, int last);
double _Complex normal(int n, double _Complex a, int last);
long double _Complex wide(int n, long double _Complex a, int last);

long by_name(int a, int b, int c, int d, int e, int f, int g, aligned_big h);
long by_name_variadic(int n, ...);

/* These use up the registers, so that some of the last are on the stack. */
double many(struct mixed a, struct pointer b, struct bytes c, struct big d,
            struct mixed e, struct bytes f, struct aligned g, struct floats h);
double _Complex many_complex(double _Complex a, float _Complex b,
    double _Complex c, long double _Complex d, double _Complex e,
    double _Complex f, float _Complex g);
double variadic(int n, ...);
double _Complex variadic_complex(int n, ...);
