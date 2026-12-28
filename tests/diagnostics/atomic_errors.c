/* Checks what can't be atomic, and how atomic types mix with others. */
typedef int array[2];
typedef const int constant;
struct pair { int a, b; };
struct flags { _Atomic int flag : 1; };
_Atomic array numbers;
_Atomic(int[2]) more_numbers;
_Atomic(void(void)) function;
_Atomic(const int) qualified;
_Atomic(constant) by_name;
_Atomic(_Atomic int) twice;
int _Atomic(int) both;
int *_Atomic(pointer);
_Atomic char text[] = "a";

int takes(_Atomic int n);
int takes(int n);

_Atomic int *next(int *p) { return p; }
int member(_Atomic struct pair *p) { return p->a; }
int increment(_Atomic struct pair *p) { (*p)++; return 0; }
int compare(_Atomic int *p, int *q) { return p == q; }
int plain(int *p) { return __c11_atomic_load(p, 5); }
