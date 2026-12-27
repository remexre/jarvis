// An environment as reinforcement learning has it: it starts, takes steps, and gives a reward.
// This is as good in a page as under Node.
import { boot, type ExecResult, type Images, type Machine } from "jarvis";

export interface Task {
  prompt: string;
  /** What is there at the start, below the user's home. */
  files: Record<string, string>;
  /** A command that prints the reward. Root runs it, so nothing that was done gets in its way. */
  grade: string;
}

export interface Observation {
  text: string;
  done: boolean;
}

export class Env {
  #machine: Machine | undefined;

  /** Machines can share images, which are loaded once. */
  constructor(readonly images: Images, readonly task: Task) {}

  /**
   * A new machine, which nothing from before is on. JavaScript in it would run outside of it, with
   * all that this program may do, so there is none.
   */
  async reset(): Promise<Observation> {
    this.close();
    const machine = (this.#machine = await boot({ images: this.images, jsProcesses: false }));
    for (const [path, text] of Object.entries(this.task.files)) await machine.writeFile(path, text);
    return { text: this.task.prompt, done: false };
  }

  /** Runs a command, or ends the episode if there is none. */
  async step(command: string | undefined): Promise<Observation> {
    if (command === undefined) return { text: "", done: true };
    const r = await this.#running.exec(command, { timeout: 10_000, maxOutput: 10_000 });
    return { text: describe(r), done: false };
  }

  async reward(): Promise<number> {
    const { code, stdout, stderr } = await this.#running.exec(this.task.grade, { user: "root", timeout: 10_000 });
    if (code !== 0) throw new Error(`cannot grade: ${stderr}`);
    return Number(stdout);
  }

  close() {
    this.#machine?.terminate();
    this.#machine = undefined;
  }

  get #running(): Machine {
    if (!this.#machine) throw new Error("reset() comes first");
    return this.#machine;
  }
}

function describe({ stdout, stderr, code, signal, timedOut, truncated }: ExecResult): string {
  const how = timedOut ? "[it took too long]" : signal ? `[${signal}]` : code ? `[exit status ${code}]` : "";
  return [stdout, truncated ? "[and more]" : "", stderr, how].filter(Boolean).join("\n");
}
