# The terminal

The page's terminal is Ghostty's. `libghostty-vt`, the part of Ghostty that
understands what programs print, runs in the browser as wasm. Coder's
[ghostty-web](https://github.com/coder/ghostty-web) draws what it says on a canvas and
reads the keyboard, the mouse and the clipboard. The font is Iosevka Term, in pieces.

```js
import { boot } from "jarvis";
import { Terminal } from "jarvis/term.js";

const term = await Terminal.create(element, { fontSize: 14 });
const machine = await boot({ terminal: term });
```

The terminal fills the element, which has to have a size of its own, and follows it.
`create()` also takes `fontFamily`, `scrollback` in lines, and a `theme` with the color
names of xterm.js. `term.ghostty` is ghostty-web's own object, whose API is mostly
xterm.js's, for everything else. The colors are xterm's, with other blues: `THEME` in
`web/jarvis/term.js`. `web/jarvis/term.js` knows nothing of the machine, and the
machine nothing of it: `boot()` in `web/jarvis/index.js` joins them, as above. See
[embedding.md](embedding.md).

A page may have several, which share Ghostty and the font, and one machine can serve them all:
`machine.openTerminal(term)` gives each a shell of its own
([embedding.md](embedding.md#more-terminals)). Keys go to the one that was clicked, or that
`term.focus()` was called for.

## The pieces

`scripts/build-terminal.sh`, or `nix build .#jarvis-terminal`, makes one directory. The
page wants it as `terminal/`, beside `term.js`.

| File | Bytes | Gzipped | |
|---|---|---|---|
| `ghostty-vt.wasm` | 875,305 | 312 K | libghostty-vt 1.1.0, Ghostty's own small build |
| `ghostty-web.js` | 307,832 | 84 K | ghostty-web at `f027daf`, patched, bundled and minified |
| `iosevka-term.css` | 21,292 | 2 K | says which piece of the font has which characters |
| `iosevka-term-regular-latin.woff2` | 9,608 | | English and most of Western Europe |
| 47 more of those | 1,213,380 | | each fetched when the first of its characters shows |

So a shell session in English adds 1.2 MB to what the page loads, or 0.4 MB
compressed. The kernel, the root filesystem and the machine were 19.9 MB before that,
or 3.2 MB compressed. `web/serve.js` does not compress.

**Ghostty.** Ghostty has released libghostty-vt by itself since November 2026, with
wasm builds and a promise of a stable ABI. It has no renderer for the web. We take
the wasm from ghostty-web's npm package, and check it against the hash that ghostty-web
pins for Ghostty's own release.

**ghostty-web** is under heavy change. The last numbered release, 0.4.0, is a year
old and has its own patched Ghostty. What we pin is from December 25, 2026, after its
move to the official library. The pin is in `scripts/build-terminal.sh` and in
`nix/packages/sources.nix`, and a new one may need changes to `term.js`. We build it
from source because the published bundle has the wasm in it a second time, as text.

**Iosevka Term** is Iosevka with every symbol one cell wide. `scripts/split-font.py`
cuts its four faces into twelve pieces each, by script and by kind of symbol. Browsers
do the rest, with CSS's `unicode-range`. The pieces leave out Iosevka's stylistic
variants, which are three quarters of it, and its ligatures, which could not form
anyway: every cell is drawn by itself. ghostty-web draws lines, blocks, Braille and
Powerline symbols without the font, so that they meet. What Iosevka lacks, such as
Chinese and emoji, comes from the system's fonts.

## The guest's side

The page's console is a virtio console, `hvc0`, and not the serial port
(`crates/core/src/console.rs`). A serial line cannot say how large the terminal is. With
this one, Linux learns the size, and sends `SIGWINCH` when it changes. The kernel's own
driver does all of it. `linux/js/hvc.patch` keeps that driver from waking a thread after
every write, which had been most of the cost of a short one:

| Million steps | 16550 | hvc0 | hvc0, patched |
|---|---|---|---|
| `seq 2000`, a write for each line | 18.1 | 30.9 | 15.3 |
| `cat` of 50 KB | 8.4 | 5.3 | 4.4 |

The firmware and the first kernel messages still come through the serial port. The
native runner, `web/run-linux.js` and the comparison with Sail have only that one, and
`linux/init` opens whichever console the kernel was told to use.

Terminals besides the console are the kernel's pseudo-terminals, as under tmux or ssh.
`/bin/pageexec` has the other end of each, and passes on what goes both ways and the size, for which
the kernel sends `SIGWINCH` too. On a shared 4-core cloud machine, under Node, a key's echo takes
3 ms at either kind, and much output is faster than at the console: 8 ms and not 26 for `seq 2000`.

`TERM` is `xterm-256color`, since programs are more likely to know it than
`xterm-ghostty`, and `COLORTERM` is `truecolor`.

## Keys

As in Ghostty, which encodes them. Some that differ from habit:

- Selecting copies. ^C is always sent to the program. Ctrl-Shift-C copies too.
- Ctrl-Shift-V pastes, and so does the browser's menu. ^V goes to the program, for which
  we patch ghostty-web (`scripts/ghostty-web.patch`), since it leaves ^V to the browser.
- Ctrl-[ is not Escape, but `ESC [91;5u`. Ghostty does that on purpose.
- Browsers keep a few for themselves, such as Ctrl-W, Ctrl-T and Ctrl-N in a window
  with tabs. A page cannot have them.

## Results, 2026-12-27

`scripts/check-terminal.sh` uses the page as a person would, in a headless Firefox 162
on Linux: it types, edits with the arrows, presses ^C, ^W and Alt-b, pastes two lines,
selects with the mouse, scrolls back, resizes the page under a program that waits for
that, under `vi` and under tmux with two halves, and looks at what the terminal shows, what the clipboard holds and
which pieces of the font were fetched. It also reads the canvas's pixels for each of the
256 colors, bold text, the cursor and a selection. At the end, it adds two more terminals to the
page, types in each after a click, runs `vi` in one and tmux in the other, makes one narrower and
the other wider, leaves one shell, closes the other terminal with `vi` in it, and opens another.

By hand, once, on December 25: colors, bold, italic, underlines, wide characters, combining marks,
Braille, Powerline symbols and emoji, by looking at them, and the bytes that 28 keys
send. ghostty-web took 5.5 MB of colored lines at 4 MB/s with nothing longer than 32 ms
between frames, on a busy 4-core cloud machine without a GPU. The guest is far slower
than that: 0.26 MB/s for `cat` of a file, and 22 KB/s for `seq`, which writes each line
by itself. With the serial port and the old terminal it was 0.18 MB/s and 19 KB/s.

## What this does not test

- **Other browsers,** or a Firefox with a window: real keyboards, input methods, a
  screen with a fractional scale, touch.
- **Screen readers.** ghostty-web has a mode for them, off by default.
- **Programs that use the mouse, or Kitty's keyboard and graphics.** libghostty-vt does
  them. Clicking on half of tmux's window is tested, and nothing else.
- **ghostty-web's wasm against Ghostty's own download.** The hash is ghostty-web's word.
