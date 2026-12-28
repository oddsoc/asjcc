/* The comma before a '...' is needed, even if there's nothing after it. */
#define first(a, ...) a
#define nothing(...) 0

int one = first(1);
int two = first(2, );
int three = nothing();
