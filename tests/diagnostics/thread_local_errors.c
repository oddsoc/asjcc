/* Each line with a comment has a mistake with _Thread_local. */
_Thread_local int a;
_Thread_local int b(void);      /* a function */
_Thread_local typedef int c;    /* a typedef */
int d(_Thread_local int a);     /* a parameter */
struct e {
    _Thread_local int a;        /* a member */
};
extern int a;                   /* it was thread-local before */
int g;
extern _Thread_local int g;     /* it wasn't thread-local before */
int h(void) {
    _Thread_local int b;        /* not static */
    static _Thread_local int c;
    return sizeof(_Thread_local int);   /* a type name */
}
