/* The length isn't known here, as the declaration with it can't be seen. */
extern int list[];
void function(void) { extern int list[3]; }
int size = sizeof list;
