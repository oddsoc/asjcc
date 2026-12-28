/* An array can get its length from an earlier declaration, even when it's defined. */
int numbers[10];
int numbers[] = {1, 2, 3};
extern char text[4];
char text[] = "a";
int rows[2][3];
int rows[][3] = {{1}, {2}};

/* This is only for the one which has the initialiser. */
typedef int List[];
List one = {1}, two = {1, 2};
extern List one;

/* Only the declarations which can be seen from somewhere affect the type there. */
int shown(void) {
    extern int hidden[];
    {
        extern int hidden[3];
        return sizeof hidden / sizeof(int) + hidden[2];
    }
}
int hidden[3] = {0, 0, 4};

/* These only hide the function and the array once they've been declared. */
int hidden_later(void) {
    int total = shown() + sizeof numbers / sizeof(int);
    {
        extern int numbers[];
        total += sizeof numbers / sizeof(int);
    }
    int shown = 1, numbers = 2;
    return total + shown + numbers;
}

int main(void) {
    if (sizeof numbers != 10 * sizeof(int) || numbers[2] != 3 || numbers[9]) return 1;
    if (sizeof text != 4 || text[0] != 'a' || text[3]) return 2;
    if (sizeof rows != 6 * sizeof(int) || rows[1][0] != 2 || rows[1][2]) return 3;
    if (sizeof one != sizeof(int) || sizeof two != 2 * sizeof(int)) return 4;
    if (hidden_later() != 30) return 5;
    return shown() == 7 ? 0 : 6;
}
