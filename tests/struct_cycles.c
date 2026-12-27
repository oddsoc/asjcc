/* Checks sizes used in declarations when structs point to each other. Returns
 * the number of the failed check. */
typedef struct value value;
typedef struct table table;
struct database { struct hook *hook; table *tables; };
struct value { struct database *db; long number; };
struct hook { value old; value *new; struct database db; };
struct table { value *last; value first[2]; struct hook (*find)(table *); };

char value_size[sizeof(value)];
char hook_size[sizeof(((value *)0)->db->hook->db) + 1];
struct outer { struct inner { int count; struct outer *up; } *in; };
struct holder { char space[sizeof(table)]; struct holder *next; };

int main(void) {
    char local[sizeof(struct hook)];
    int word = sizeof(void *);
    if (sizeof value_size != 2 * word || sizeof hook_size != 2 * word + 1)
        return 1;
    if (sizeof(struct holder) != 7 * word || sizeof local != 5 * word) return 2;

    struct inner in = {4, 0};
    struct outer out = {&in};
    out.in->up = &out;
    if (out.in->up->in->count != 4) return 3;
    return 0;
}
