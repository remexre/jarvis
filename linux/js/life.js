#!/bin/js
// The Game of Life on a canvas of the page around the machine: web/demo.html offers
// one. The program holds the canvas itself, so a frame costs no system calls.
// life.js [GENERATIONS]
const generations = Number(sys.argv[1] ?? Infinity);
const canvas = await sys.page.take("canvas");
const { width: w, height: h } = canvas;
const context = canvas.getContext("2d");
const hue = Number(sys.text(sys.readFile("/page/hue")));

let cells = new Uint8Array(w * h);
sys.syscall("getrandom", sys.out(cells), cells.length, 0);
cells = cells.map((x) => x < 64);
let next = new Uint8Array(w * h);

for (let n = 0; n < generations; n++) {
  context.clearRect(0, 0, w, h);
  context.fillStyle = `oklch(60% .13 ${hue})`;
  for (let y = 0; y < h; y++)
    for (let x = 0; x < w; x++) {
      const [up, down] = [((y + h - 1) % h) * w, ((y + 1) % h) * w];
      const [left, right] = [(x + w - 1) % w, (x + 1) % w];
      const at = y * w;
      const around = cells[up + left] + cells[up + x] + cells[up + right] + cells[at + left] + cells[at + right]
        + cells[down + left] + cells[down + x] + cells[down + right];
      if (cells[at + x]) context.fillRect(x, y, 1, 1);
      next[at + x] = around === 3 || (around === 2 && cells[at + x]);
    }
  [cells, next] = [next, cells];
  // The canvas shows what was drawn when the program lets go of its worker.
  await new Promise((f) => setTimeout(f, 50));
}
