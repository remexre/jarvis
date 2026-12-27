// In a page: the same environment, and a machine that one can type at.
import { boot, isolate, loadImages, value } from "jarvis";
import { Terminal } from "jarvis/term.js";
import { Env } from "./env.js";
import { players, sorting } from "./tasks.js";

const status = document.getElementById("status")!;
try {
  await isolate(); // does nothing if the server sends the two headers
  const images = await loadImages("images");
  const env = new Env(images, sorting);
  for (const { name, steps, reward } of players) {
    status.textContent = `${name} …`;
    await env.reset();
    for (const command of steps) await env.step(command);
    const got = await env.reward();
    if (got !== reward) throw new Error(`${name}: ${got}`);
  }
  env.close();

  const terminal = await Terminal.create(document.getElementById("screen")!);
  const machine = await boot({ images, terminal });
  machine.expose("title", value({ get: () => document.title, set: (text) => void (document.title = text) }));
  await machine.exec("echo 'set from the guest' >/page/title");
  status.textContent = `done: ${document.title}`;
} catch (e) {
  status.textContent = `Error: ${e instanceof Error ? e.message : e}`;
}
