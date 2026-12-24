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
struct holder { char space[sizeof(table)]; struct holder *next; };

int main(void) {
    char local[sizeof(struct hook)];
    if (sizeof value_size != 16 || sizeof hook_size != 17) return 1;
    if (sizeof(struct holder) != 56 || sizeof local != 40) return 2;
    return 0;
}
