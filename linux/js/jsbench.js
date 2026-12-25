#!/bin/js
// What a system call costs. linux/js/bench.c is the same for an ordinary process.
const time = (what, n, f) => {
  f();
  const t = performance.now();
  for (let i = 0; i < n; i++) f();
  const us = ((performance.now() - t) * 1000) / n;
  console.log(`${what.padEnd(28)} ${us.toFixed(1).padStart(9)} us`);
  return us;
};
const n = Number(sys.argv[1] ?? 2000);
time("getppid()", n, () => sys.getppid());
const fd = sys.open("/dev/zero");
const small = new Uint8Array(64);
const big = new Uint8Array(60 << 10);
time("read() of 64 bytes", n, () => sys.read(fd, small));
time("read() of 60 KiB", n / 4, () => sys.read(fd, big));
const out = sys.open("/dev/null", "w");
time("write() of 60 KiB", n / 4, () => sys.write(out, big));
time("spawn() and wait(), true", n / 40, () => sys.wait(sys.spawn("/bin/true", ["true"])));
time("the same of js", n / 80, () => sys.wait(sys.spawn("/bin/js", ["js", "-e", ""])));
