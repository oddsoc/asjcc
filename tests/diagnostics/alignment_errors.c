/* Each line with a comment has a mistake with an alignment. */
_Alignas(3) int a;              /* not a power of two */
_Alignas(2) int b;              /* less than an int needs */
_Alignas(8) typedef int c;      /* a typedef */
_Alignas(8) int d(void);        /* a function */
int e(_Alignas(8) int a);       /* a parameter */
struct f {
    _Alignas(8) int a : 3;      /* a bit-field */
    _Alignas(2) int b;          /* less than an int needs */
};
int g = sizeof(_Alignas(8) int);    /* a type name */
int h, _Alignas(8) i;           /* only part of the declaration */
int j(void) {
    register _Alignas(8) int a = 1; /* a register variable */
    return (_Alignas(8) int)a;  /* a cast */
}
