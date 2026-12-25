#!/bin/js
// wc, for comparison with BusyBox's: wc.js [FILE]...
const files = sys.argv.slice(1);
const total = [0, 0, 0];
const print = (c, name) => console.log(c.map((n) => String(n).padStart(9)).join(" ") + (name ? ` ${name}` : ""));
for (const f of files.length ? files : [undefined]) {
  const fd = f === undefined ? 0 : sys.open(f);
  const c = [0, 0, 0];
  let inWord = false;
  for (let b; (b = sys.read(fd)).length; ) {
    c[2] += b.length;
    for (const x of b) {
      const space = x === 32 || (x >= 9 && x <= 13);
      if (x === 10) c[0]++;
      if (!space && !inWord) c[1]++;
      inWord = !space;
    }
  }
  if (f !== undefined) sys.close(fd);
  print(c, f);
  c.forEach((n, i) => (total[i] += n));
}
if (files.length > 1) print(total, "total");
