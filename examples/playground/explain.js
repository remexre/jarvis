const SIZE = { b: 1, h: 2, w: 4, y: 8 }; // what an instruction's last letter says, y for a capability
const CAPABILITY = 14; // SEGV_CAPACCESSERR: the hart refused to use a pointer

/**
 * What ended a program, from what run.gdb wrote down: words for it, and the line of main.c.
 * Nothing if it ended by itself.
 */
export function explain(log) {
  if (/^\[Inferior 1 .* exited /m.test(log)) return;
  // Signals before the last had a handler.
  const last = log.slice(Math.max(0, log.lastIndexOf(" received signal ")));
  const [, signal] = /signal (\w+)/.exec(last);
  const frames = [...last.matchAll(/^#\d+ +(?:0x\w+ in )?(\S+) \(.*?(?: at main\.c:(\d+))?$/gm)];
  const ours = frames.findIndex(([, , line]) => line);
  const line = frames[ours]?.[2] ?? /^Line (\d+) of "main\.c"/m.exec(last)?.[1];
  const callee = frames[ours - 1]?.[1].replace("__libc_", "");
  const where = [signal, line && ` at line ${line}`, callee && `, in ${callee}()`].filter(Boolean).join("");
  const why = signal === "SIGSEGV" ? reason(last) : signal === "SIGKILL" ? "Perhaps there was no memory left." : "";
  return { line, text: why ? `${where}\n${why}` : where };
}

function reason(log) {
  if (Number(/^si_code (\d+)/m.exec(log)[1]) !== CAPABILITY)
    return "An ordinary page fault: the pointer is good, but no memory is there, as after free() or when the stack is full.";
  // The instruction, such as "sw a0,0(a1)", and the pointer in its register, such as
  // "ca1  0x3e08400093dbc010  0x93dbc010 [V:0000:C:rw.C.l..:0:.:0x93dbc000-0x93dbc010]"
  const [, op, offset, name] = /^=> .*:\t(\S+)\t.*?(-?\d*)\((\w+)\)/m.exec(log) ?? [];
  if (!op) return "A capability violation: that is no pointer to a function.";
  const register = new RegExp(`^c${name === "s0" ? "fp" : name}\\s+\\S+\\s+(\\S+)(?:.*\\[(.):\\w+:.:.(.).*:(.):(\\w+)-(\\w+)\\])?`, "m");
  const [, address, tag, w, seal, base, end] = register.exec(log) ?? [];
  if (tag !== "V")
    return Number(address ?? 0) === 0
      ? "A capability violation: this is a null pointer."
      : `A capability violation: ${address} has no tag, so it is only a number. A pointer loses its tag when it is made from a number, or moved far out of its bounds.`;
  if (seal === "S") return "A capability violation: a pointer to a function is sealed, so it can be called and nothing else.";
  const at = Number(address) + Number(offset) - Number(base);
  const size = SIZE[/([bhwy])u?(?:\.(?:aq|rl|aqrl))?$/.exec(op)?.[1]] ?? 1;
  const bytes = (from, size) => (size === 1 ? `byte ${from}` : `bytes ${from} to ${from + size - 1}`);
  return `A capability violation: the pointer covers ${bytes(0, end - base)}${w === "w" ? "" : ", only for reading"}, and this tried to ${op.startsWith("l") ? "read" : "write"} ${bytes(at, size)}.`;
}
