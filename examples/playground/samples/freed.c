#include <stdio.h>
#include <stdlib.h>
#include <string.h>

int main(void) {
  // free() gives a block as large as this back to the kernel. Small ones stay, so using
  // those afterwards goes unnoticed: try it with 100 bytes.
  size_t size = 1000 * 1000;
  char *text = malloc(size);
  strcpy(text, "still here?");
  puts(text);
  free(text);
  puts(text);
}
