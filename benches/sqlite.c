/* Runs some queries against SQLite, printing what they return. */
#include <stdio.h>

typedef struct sqlite3 sqlite3;
int sqlite3_open(const char *, sqlite3 **);
int sqlite3_exec(sqlite3 *, const char *,
                 int (*)(void *, int, char **, char **), void *, char **);
int sqlite3_close(sqlite3 *);

static const char *const queries[] = {
    "create table t(a integer primary key, b text, c real, d blob);",
    "with recursive n(i) as (select 1 union all select i + 1 from n"
    " where i < 60000) insert into t select i,"
    " printf('row%05d', (i * 7919) % 60000), i * 0.37 - 1000, zeroblob(3)"
    " from n;",
    "create index ib on t(b); create index ic on t(c, a);",
    "select count(*), sum(a), avg(c), min(b), max(b), total(c) from t;",
    "select b, c from t where c between 5 and 9 order by b desc limit 12;",
    "select a % 7 as k, count(*), group_concat(a % 11) from"
    " (select a from t limit 300) group by k having count(*) > 3"
    " order by 2, 1;",
    "select x.a, y.b from t x join t y on x.a = y.a + 13"
    " where x.b like 'row000%' order by x.a limit 20;",
    "update t set c = c * 2.5, b = upper(b) where a % 3 = 0;"
    " delete from t where a % 5 = 0;"
    " select count(*), sum(c), max(length(b)) from t;",
    "select a, row_number() over (partition by a % 4 order by c desc),"
    " lag(b) over (order by a) from t where a < 60 order by a;",
    "select round(3.14159, 3), hex('abc'), substr('hello', 2, 3),"
    " abs(-9223372036854775807), 1e300 * 1e10, typeof(1 / 2.0), 17 % 5,"
    " -7 / 2, ~5, 3 << 4, cast('12.5xyz' as real), 0.1 + 0.2;",
    "select date('2024-02-29', '+1 year'), strftime('%J', '2000-01-01');",
    "select json_extract('{\"a\":[1,2,{\"b\":3.5}]}', '$.a[2].b'),"
    " json_group_array(value) from json_each('[5,4,3]');",
    "begin; insert into t(a, b) values (999999, 'zz'); rollback;"
    " select count(*) from t; vacuum; pragma integrity_check;"
    " select sum(a) from t;",
    "create trigger tr after insert on t begin"
    " update t set c = -1 where a = new.a; end;"
    " insert into t(a, b) values (777777, 'q');"
    " select * from t where a = 777777;",
    "explain query plan select * from t x, t y where x.c = y.c"
    " and y.b > 'row5';",
    /* This one is meant to fail. */
    "select missing from t;",
};

static int print_row(void *data, int count, char **values, char **names) {
    for (int i = 0; i < count; i++)
        printf("%s%s", i ? "|" : "", values[i] ? values[i] : "NULL");
    printf("\n");
    return 0;
}

int main(void) {
    sqlite3 *db;
    if (sqlite3_open(":memory:", &db)) return 1;

    for (int i = 0; i < sizeof(queries) / sizeof(queries[0]); i++) {
        char *error = 0;
        int result = sqlite3_exec(db, queries[i], print_row, 0, &error);
        printf("-- %d: %d %s\n", i, result, error ? error : "");
    }
    return sqlite3_close(db);
}
