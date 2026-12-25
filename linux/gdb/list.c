// A program to try gdb on, see docs/debugging.md. `list` ends well. `list 8` writes past
// the end of what malloc() gave it, and is stopped.
#include <pthread.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

struct node {
  int value;
  struct node *next;
  char name[8];
};

static struct node *push(struct node *head, int value, const char *name) {
  struct node *n = malloc(sizeof *n);
  n->value = value;
  n->next = head;
  strcpy(n->name, name);
  return n;
}

int sum(struct node *n) {
  int s = 0;
  for (; n; n = n->next) s += n->value;
  return s;
}

static int hits;

static void on_signal(int sig) {
  hits += sig;
}

static void *run(void *arg) {
  int *p = arg;
  *p += 1;
  return p;
}

int main(int argc, char **argv) {
  struct node *list = NULL;
  list = push(list, 1, "one");
  list = push(list, 2, "two");
  list = push(list, 39, "many");
  printf("sum %d\n", sum(list));

  signal(SIGUSR1, on_signal);
  raise(SIGUSR1);
  pthread_t t;
  pthread_create(&t, NULL, run, &hits);
  pthread_join(t, NULL);
  printf("hits %d\n", hits);

  if (argc > 1) list->name[atoi(argv[1])] = '!';
  printf("%s\n", list->name);
  return 0;
}
