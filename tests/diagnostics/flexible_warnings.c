/* Checks where a struct which ends in an array without a length can be. */
struct text { int length; char data[]; };
union either { struct text text; int n; };

struct outer { int n; struct text inner; };
struct with_union { union either either; };
struct text array[2];

struct text *pointers[2];
struct link { struct text *text; };
