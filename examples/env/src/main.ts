// Under Node: every player gets a machine, all at the same time.
import { loadImages } from "jarvis";
import { Env } from "./env.js";
import { players, sorting } from "./tasks.js";

const images = await loadImages(new URL("env-images/", import.meta.url));
const wrong = await Promise.all(
  players.map(async ({ name, steps, reward }) => {
    const env = new Env(images, sorting);
    await env.reset();
    for (const command of [...steps, undefined]) {
      const { text } = await env.step(command);
      if (command) console.log(`${name} $ ${command}\n${text}`);
    }
    const got = await env.reward();
    env.close();
    console.log(`${name}: ${got}`);
    return got !== reward;
  }),
);
if (wrong.some(Boolean)) throw new Error("that is not what they should get");
