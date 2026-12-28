/* Only one which other files could use can go without a length. */
int shared[];
extern int elsewhere[];
static int hidden[];
static int initialised[] = {1, 2};
int *all[] = {shared, elsewhere, hidden, initialised};
