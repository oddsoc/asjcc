/* These don't declare anything, so aren't declarations. */
#define DEFINE(name) int name(void) { return 0; }

DEFINE(first);
int x;;
void second(void) { ;; }
