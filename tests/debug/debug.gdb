set pagination off
set width 0
set print address off
set debuginfod enabled off
break leaf
break debug.c:43
break loop
break many
run

echo \n-- Called through a pointer\n
info args
backtrace
next
info locals
up
info locals
whatis node.at
whatis callback
ptype struct node
print node.next->name
print total
print ratio
print grid
print per_thread
print BLUE
print sizeof(Point)

echo \n-- A variable which hides another\n
continue
info locals
print n
delete 2
finish

echo \n-- An aligned frame\n
continue
backtrace
up
info locals
print (long)&buffer % 64
down
finish

echo \n-- Arguments on the stack\n
continue
info args

echo \n-- Stops once, rather than each time round\n
continue
backtrace
next
next
print n

echo \n-- Lengths which aren't constant\n
tbreak debug.c:69
continue
info locals
print sizeof grid

echo \n-- Complex numbers\n
tbreak debug.c:76
continue
info locals
ptype z
continue
