// The layout that web/jarvis/proc.js, web/jarvis/machine.js and linux/js/js.c agree on.
// docs/js-processes.md explains it. Everything is a little-endian 32-bit word.

/** A channel's window: a header, then data. */
export const WINDOW = 64 << 10;
export const HEADER = 1024;

// Header words. The worker and the machine share STATE and SIGNAL, which are in
// the SharedArrayBuffer only. The rest is copied to and from the guest.
export const STATE = 0; // whose turn it is
export const SIGNAL = 1; // a signal is waiting to be collected
export const OP = 2;
export const NR = 3; // system call number
export const FLAGS = 4;
export const IN_OFF = 5; // what to copy into the guest, in bytes
export const IN_LEN = 6;
export const OUT_OFF = 7; // what to copy back
export const OUT_LEN = 8;
export const TABLE_OFF = 9; // the block that gets pointers put in it
export const TABLE_LEN = 10;
export const FIX_OFF = 11; // where those pointers go, and what they are
export const FIX_COUNT = 12;
export const RET = 13;
export const PENDING = 14; // signals caught, two words
export const ARGS = 16; // six arguments of four words
export const CAP = 40; // a returned capability: handle, address, base, length, permissions, flags
/** How much of the header the machine copies. */
export const COPIED = 256;

// STATE
export const JS = 0; // the worker runs
export const GUEST = 1; // the worker waits for the guest

// OP
export const SYSCALL = 0;
export const HELLO = 1;
export const POLL = 2;
export const SPAWN = 3;
export const SIGACTION = 4;
export const NARROW = 5;
export const DROP = 6;
export const LOAD = 7;
export const STORE = 8;
export const READ = 9;
export const WRITE = 10;
export const CRASH = 11; // from the machine, not the worker

// FLAGS
export const RETURNS_CAP = 1; // the result is a pointer: keep it, return a handle
export const CLIP = 2; // copy back only as many bytes as the result says
export const TABLE_OUT = 4; // copy the pointer block back, without its pointers

// Kinds of argument, in the first of their four words
export const INT = 0; // value
export const DATA = 1; // offset in the window, length
export const TABLE = 2; // offset in the pointer block, length
export const HANDLE = 3; // handle, offset, length or -1

// What the guest rings with
export const RING_REPLY = 1;
export const RING_SIGNAL = 2;

// --- /page -----------------------------------------------------------------
// The other user of windows: drivers/misc/jarvis-page.c in linux/js/linux.patch.
// docs/embedding.md explains it. These bells are for the page, web/jarvis/page.js.
export const RING_TREE = 16; // ready for changes to the tree
export const RING_READ = 17;
export const RING_WRITE = 18;
export const RING_COMMIT = 19;

// Header words of an open file
export const NODE = 0;
export const HOW = 1;
export const PID = 2;
export const READ_DONE = 3;
export const READ_RET = 4;
export const WRITE_DONE = 5;
export const WRITE_RET = 6;
export const WRITE_LEN = 7;
export const COMMIT_DONE = 8;
export const COMMIT_RET = 9;
export const READ_LAST = 10; // the file ends after this answer
/** Bytes of data each way: first what the page says, then what the guest does. */
export const HALF = (WINDOW - HEADER) / 2;

// HOW
export const HOW_READ = 1;
export const HOW_WRITE = 2;
export const HOW_APPEND = 4;
export const HOW_CALL = 8;

// Changes to the tree: words op, id, parent, kind, mode, and length of the name,
// then the name, padded.
export const TREE_END = 0;
export const TREE_ADD = 1;
export const TREE_REMOVE = 2;
export const TREE_MORE = 3; // the end of this window, but not of the list
export const DIR = 0;
export const STREAM = 1;
export const COMMAND = 2;

// The first byte of a message in a call of a command. linux/js/page.c has the
// first five, web/jarvis/sys.js the rest.
export const RUN = "R"; // cwd, number of arguments, arguments, environment
export const INPUT = "0"; // asks for standard input, or is some
export const OUTPUT = "1";
export const ERROR_OUTPUT = "2";
export const EXIT = "x"; // and a byte, the status
export const CALL = "J"; // length, arguments in JSON
export const RESULT = "r"; // the start of a result in JSON, up to the end of file
export const THROWN = "e"; // the same of an error

// The control block that everybody shares.
export const BELL = 0; // counts anything that the machine should wake up for
export const MESSAGES = 1; // counts messages posted to the machine
export const CONTROL_BYTES = 64;
