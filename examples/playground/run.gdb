# Runs a program to its end, and writes down where each signal came, in run.log. The program has
# the terminal for itself, and may have handlers for signals, as without gdb.
set width 0
set logging file run.log
set logging overwrite on
set logging redirect on
set logging enabled on
run </dev/null
while $_isvoid($_exitcode) && $_isvoid($_exitsignal)
  # For a fault, this says of what kind it was.
  printf "si_code %d\n", $_siginfo.si_code
  backtrace 50
  # Whoever made the call, if it went where no code is.
  info line *($ra - 1)
  info registers
  # The last, because this file ends here if there is no memory at that address.
  x/i $pc
  continue
end
if $_isvoid($_exitsignal)
  quit $_exitcode
end
