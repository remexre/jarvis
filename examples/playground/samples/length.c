#include <stdio.h>
#include <string.h>

struct request {
  char text[8];
  int length; // whoever sends this can say anything
};

// Sends back what came, and more, like Heartbleed.
void answer(struct request *r) {
  char reply[64];
  memcpy(reply, r->text, r->length);
  printf("%.*s\n", r->length, reply);
}

int main(void) {
  struct request honest = {"bird", 4}, liar = {"hat", 60};
  answer(&honest);
  answer(&liar);
}
