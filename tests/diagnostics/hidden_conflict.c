/* These are the same variable, although neither declaration can see the other. */
void first(void) { extern int shared; }
void second(void) { extern float shared; }
