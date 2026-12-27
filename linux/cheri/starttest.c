/*
 * What a program's data starts out with. On a read-only disk, the kernel has put the
 * capabilities there, in pages that every process of the program shares until it writes to
 * them (linux/cheri/exec.patch). Elsewhere, the program does so itself. It has to come out
 * the same, tags and bounds and all: this makes each of them again, and compares.
 *
 *   starttest          says which it was, and whether they are the same
 *   starttest change   also writes to all of its data, which nobody else may see
 */
#include <cheri_init_globals.h>
#include <cheriintrin.h>
#include <stdio.h>
#include <string.h>
#include <sys/auxv.h>

static int number = 5;
int *const constant = &number;
const char *const names[] = {"a", "bc", "def"};
int (*const function)(const char *, ...) = printf;
char big[100000], *middle = big + 777;
/* Where stdio starts to write differs from before the first output. */
extern FILE *const stdout;

int main(int argc, char **argv)
{
	void *rw = getauxptr(AT_CHERI_EXEC_RW_CAP), *rx = getauxptr(AT_CHERI_EXEC_RX_CAP);
	const struct capreloc *list = cheri_address_set(rx, cheri_address_get(__start___cap_relocs));
	const int n = cheri_address_get(__stop___cap_relocs) - cheri_address_get(list);
	static int bad, in_stdout, shared;
	static void *was, *volatile *at;
	static struct capreloc one;

	shared = !!(getauxval(AT_FLAGS) & 1 << 16);
	for (int i = 0; i < n / (int)sizeof one; i++) {
		memcpy(&one, &list[i], sizeof one);
		at = cheri_address_set(rw, one.capability_location);
		was = *at;
		cheri_init_globals_impl(&one, &one + 1, rw, rx, rx, 0, 0);
		if (__builtin_cheri_equal_exact(was, *at))
			continue;
		if (one.capability_location - cheri_address_get(stdout) < 256)
			in_stdout++;
		else if (bad++ < 5)
			printf("%x: %#p should be %#p\n", one.capability_location, was, *at);
	}
	if (number != 5 || *constant != 5 || strcmp(names[2], "def") || function != printf ||
	    middle != big + 777 || !__builtin_cheri_equal_exact(middle, &big[777]))
		bad++;
	if (argc > 1 && !strcmp(argv[1], "change")) {
		number = 6;
		memset(big, 1, sizeof big);
		middle = NULL;
	}
	printf("%s: %d of %zu capabilities are wrong\n", shared ? "shared" : "own", bad, n / sizeof one);
	return bad || in_stdout > 4;
}
