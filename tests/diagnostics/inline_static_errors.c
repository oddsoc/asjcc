/* What another file defines as well can't use this file's static things. */
static int counter;
static const int table[2] = { 1, 2 };

inline int allowed(void) { static const int n = 1; return n; }
inline int also_defined_here(void) { return counter; }
extern inline int also_defined_here(void);
static inline int only_here(void) { static int n; return n++ + table[0]; }

inline int next(void) { static int n; return ++n; }
