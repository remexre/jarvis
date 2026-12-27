// Counts how many of the numbers on its input are in order, so that a task can give points for
// part of the work: `grade` prints a number from 0 to 1.
#include <stdio.h>

int main(void) {
  long last, next, good = 0, all = 0;
  if (scanf("%ld", &last) != 1) return puts("0") < 0;
  while (scanf("%ld", &next) == 1) all++, good += last <= next, last = next;
  printf("%g\n", all ? (double)good / all : 1);
}
