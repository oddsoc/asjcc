/* Both parts have to have the same type. */
double _Complex valid = __builtin_complex(1.0, 2.0);
double _Complex invalid = __builtin_complex(1.0, 2.0f);
