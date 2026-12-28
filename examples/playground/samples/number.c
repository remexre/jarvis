#include <stdint.h>
#include <stdio.h>

int main(void) {
  int secret = 42;
  int *pointer = &secret;
  uint32_t address = (uint32_t)(uintptr_t)pointer;
  printf("%d is at 0x%x\n", *pointer, address);

  // The right address, and still only a number.
  int *forged = (int *)(uintptr_t)address;
  printf("%d\n", *forged);
}
