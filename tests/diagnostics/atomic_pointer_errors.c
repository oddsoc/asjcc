/* A member of an atomic struct can't be used safely, and a pointer to an atomic object
   isn't the same as one to any other. */
struct pair { int a, b; };

int all(_Atomic struct pair *p) { struct pair pair = *p; return pair.a; }
int member(_Atomic struct pair *p) { return p->a; }
void *any(_Atomic int *p) { return p; }
_Atomic int *next(int *p) { return p; }
