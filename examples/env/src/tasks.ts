import type { Task } from "./env.js";

export const sorting: Task = {
  prompt: "Put the numbers of numbers.txt into sorted.txt in order, one on each line.",
  files: { "numbers.txt": "5\n11\n2\n40\n3\n8\n" },
  grade: "if [ -e ~user/sorted.txt ]; then grade <~user/sorted.txt; else echo 0; fi",
};

/** In place of a model: what somebody would type, and the reward that it should bring. */
export const players = [
  { name: "sorts them", steps: ["cat numbers.txt", "sort -n numbers.txt >sorted.txt"], reward: 1 },
  { name: "sorts them as text", steps: ["sort numbers.txt >sorted.txt"], reward: 0.6 },
  { name: "waits forever", steps: ["cat numbers.txt | sleep 1000"], reward: 0 },
  { name: "breaks everything", steps: ["doas rm -rf /usr/bin/sort /home/user/numbers.txt"], reward: 0 },
];
