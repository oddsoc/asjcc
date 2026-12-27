/* Each of these functions has a mistake in it. */
int not_a_definition(a);
int undeclared(a, b) int a; { return a; }
int not_a_param(a) int a, b; { return a; }
int initialised(a) int a = 1; { return a; }
int repeated(a) int a; char a; { return a; }
register int variable;
auto int another;
