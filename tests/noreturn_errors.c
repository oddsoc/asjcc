/* Each line with a comment has a mistake with _Noreturn. */
_Noreturn void a(void);
_Noreturn int b;                /* a variable */
void _Noreturn (*c)(void);      /* a pointer to a function */
typedef _Noreturn void d(void); /* a typedef */
int e(_Noreturn int a);         /* a parameter */
struct f {
    _Noreturn int a;            /* a member */
};
int g(void) {
    return sizeof(_Noreturn int);   /* a type name */
}
_Noreturn;                      /* nothing is declared */
