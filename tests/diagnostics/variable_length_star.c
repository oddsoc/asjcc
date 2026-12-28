/* A length can be left out with a * when declaring a function, but not defining it. */
int sum(int n, int list[*][*]);
int sum(int n, int list[n][*]) { return list[0][0]; }
