/* In place of gnulib's, which reads a word at a time and so past the end of the
   object. */
#include <config.h>
#include <string.h>

void *
rawmemchr (const void *s, int c)
{
  const unsigned char *p = s;
  while (*p != (unsigned char) c)
    p++;
  return (void *) p;
}
