#!/bin/js
// A Linux process whose code is JavaScript.
console.log(`hello from pid ${sys.getpid()}, child of ${sys.getppid()}`);
console.log("argv:", sys.argv);
console.log("uname:", sys.text(sys.readFile("/proc/version")).trim());
