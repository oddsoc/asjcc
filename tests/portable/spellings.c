/* Digraphs, trigraphs, and names with universal characters. Returns the number
 * of the failed check. */
%:define STRING(x) %:x
%:define JOIN(a, b) a %:%: b
??=define ONE 1??/
1
#define \u00c1 5
#define ADD(\u00e9) (\u00E9 + 1)

struct \u00C0 { int \u00C1x; };
enum { \u03C0\u00b2 = 9 };

int \u00e9_values[2] = { 1, 2 };
int *\u00e9_second = &\u00e9_values[1];

static int subscript(int a<::>, int n) <% return a<:n:>; %>
static int long_\u00e9_name_with_more_after_it(void) { return 7; }

int main(void) ??<
    int a??(3??) = ??< 1, 2, 3 ??>;
    const char *s = STRING(\u00c1);
    struct À x = { 4 };

    if (subscript(a, 2) != 3) return 1;
    if (ONE != 11) return 2;
    if ((6 ??' 3) != 5 || (5 ??! 2) != 7 || ??-0 != -1) return 3;
    if (sizeof "??/n??)" != 3) return 4;
    if (\U000000C1 != 5 || Á != 5) return 5;
    if (ADD(2) != 3) return 6;
    if (x.\U000000c1x != 4 || x.Áx != 4) return 7;
    if (s[0] != '\xc3' || s[1] != '\x81' || s[2]) return 8;
    if (JOIN(\u03c0, \u00B2) != 9 || π² != 9) return 9;
    if (long_é_name_with_more_after_it() != 7) return 10;
    if (*é_second + é_values[0] != 3) return 12;
    goto \u00ff;
    return 11;
ÿ:
    return 0;
??>
