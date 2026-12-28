/* This also applies to a type inside the length of a parameter. */
int sum(int list[sizeof(int[*])]);
int sum(int list[sizeof(int (*)[*])]) { return list[0]; }
