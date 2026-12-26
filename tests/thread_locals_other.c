/* The variable which thread_locals.c shares with another file. */
_Thread_local int other = 100;

int next_other(void) { return ++other; }
int *address_of_other(void) { return &other; }
