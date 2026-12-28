/* Checks strings and characters which have a prefix. */
#include <stddef.h>
#include <uchar.h>
#include <wchar.h>

#define L 5
#define JOIN(a, b) a b

#if L'\400' != 256 || L'\xffffffff' > 0 || u'a' - 98 < 0 || U'\u20ac' != 0x20ac
#error wrong values
#endif

_Static_assert(1, L"any prefix " "will do");

const wchar_t wide[] = L"foo";
wchar_t exact[3] = L"abc";
wchar_t longer[6] = {L"ab"};
int ints[] = {L"a" "b" L"c",};
char16_t utf16[] = u"a\U0001F600é";
char32_t utf32[] = U"a\U0001F600é";
char utf8[] = u8"a\U0001F600é";
unsigned char bytes[] = u8"\xff";
wchar_t rows[][3] = {L"ab", L"cd", {L'e', L'f'}};
const wchar_t *pointers[] = {L"one", L"two", L"one" + 1};
struct { char c; wchar_t s[4]; char16_t t[3]; } object = {'x', L"hi", u"yo"};
wchar_t replaced[2][4] = {[0] = L"wxyz", [0][1] = L'!', [1] = L"p"};
wchar_t from_wide = L'\xffffffff';
char16_t from_utf16 = u'\xffff';

static int same_type(void) {
    return _Generic(L'a', wchar_t: 1, default: 0)
        && _Generic(u'a', char16_t: 1, default: 0)
        && _Generic(U'a', char32_t: 1, default: 0)
        && _Generic(L"a", wchar_t *: 1, default: 0)
        && _Generic(u"a", char16_t *: 1, default: 0)
        && _Generic(U"a", char32_t *: 1, default: 0)
        && _Generic(u8"a", char *: 1, default: 0);
}

static int classify(char32_t c) {
    switch (c) {
    case u'a': return 1;
    case U'\U0001F600': return 2;
    case L'é': return 3;
    default: return 0;
    }
}

/* An enum with a negative value is the same type as int, and so wchar_t. */
enum letter { NONE = -1, LETTER_C = 'c' };
enum letter letters[] = L"abc";
enum letter letter_rows[2][3] = {L"ab", {L"c"}};

int main(void) {
    if (sizeof wide != 16 || wcscmp(wide, L"foo")) return 1;
    if (exact[2] != L'c' || longer[1] != 'b' || longer[2] || longer[5]) return 2;
    if (sizeof ints != 4 * sizeof(int) || ints[2] != 'c' || ints[3]) return 3;
    if (sizeof utf16 != 10 || utf16[1] != 0xD83D || utf16[2] != 0xDE00
        || utf16[3] != 0xE9 || utf16[4]) return 4;
    if (sizeof utf32 != 16 || utf32[1] != 0x1F600 || utf32[2] != 0xE9) return 5;
    if (sizeof utf8 != 8 || (unsigned char)utf8[1] != 0xF0) return 6;
    if (sizeof bytes != 2 || bytes[0] != 255) return 7;
    if (sizeof rows != 36 || rows[1][1] != 'd' || rows[2][1] != 'f') return 8;
    if (wcscmp(pointers[1], L"two") || pointers[2][0] != L'n') return 9;
    if (object.s[1] != 'i' || object.s[2] || object.t[1] != u'o') return 10;
    if (replaced[0][0] != 'w' || replaced[0][1] != '!' || replaced[0][3] != 'z'
        || replaced[1][0] != 'p' || replaced[1][1]) return 11;
    if (from_wide != -1 || from_utf16 != 65535) return 12;
    if (!same_type()) return 13;
    if (classify('a') != 1 || classify(0x1F600) != 2 || classify(0xE9) != 3)
        return 14;

    /* These are local, so are made in a different way. */
    wchar_t local[5] = L"a\x12345678" "b";
    char16_t local16[] = u"12345";
    if (local[1] != 0x12345678 || local[2] != 'b' || local[4]) return 15;
    wchar_t indexed[] = {L"xyz"[1], L"x"[1]};
    if (sizeof indexed != 8 || indexed[0] != 'y' || indexed[1]) return 15;
    if (sizeof local16 != 12 || local16[4] != '5' || local16[5]) return 16;

    /* The strings in each of these have the same bytes, or nearly. */
    const char *narrow = "a\0\0\0b\0\0";
    if (narrow[4] != L"ab"[1] || (void *)narrow == (void *)L"ab") return 17;
    if ((size_t)L"q" % sizeof(wchar_t) || (size_t)u"q" % sizeof(char16_t))
        return 18;

    if (sizeof letters != 16 || letters[2] != LETTER_C) return 22;
    if (letter_rows[0][1] != 'b' || letter_rows[1][0] != LETTER_C) return 22;

    if (L"a" "\xff"[0] != 'a' || JOIN("", L"\xffff")[0] != 0xFFFF) return 19;
    if (L != 5 || sizeof L"" != 4 || sizeof u'a' != 2 || u'a' - 98 > 0) return 20;
    if ('\377' != (char)-1 || '\xe9' != (char)0xe9 || 'ab' != 24930) return 21;
    return 0;
}
