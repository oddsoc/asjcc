/* Checks that errors are shown where they were written. The expected errors are
 * in error_places.txt. After an error the parser carries on from the next ;, so
 * there's one after each function. */
#include "include/errors.h"

int in_a_macro(int a) {
    return DOUBLE_ROUND(a);
}
;
int in_an_argument(int a) {
    return ROUND(b);
}
;
int on_a_continued_line(int a) {
	return a + \
		missing;
}
;
int made_by_a_macro(void) {
    return JOIN(no, name);
}
;
#line 100 "renamed.y"
int after_a_line_directive(void) {
    return z;
}
