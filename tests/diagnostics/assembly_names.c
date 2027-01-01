int f(int) __asm__("g");
int f(int) __asm__("h");
int fine(int) __asm__("g");
int main(void) {
    int local __asm__("eax");
    return 0;
}
