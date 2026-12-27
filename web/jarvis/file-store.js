// @ts-nocheck
// web/jarvis/store.js in a directory of this computer, under Node.
import { closeSync, constants, fdatasyncSync, fstatSync, ftruncateSync, mkdirSync, openSync, readSync, writeSync } from "node:fs";
import { Server } from "./p9.js";
import { Store } from "./store.js";

function open(path) {
  const fd = openSync(path, constants.O_RDWR | constants.O_CREAT, 0o600);
  return {
    read: (buffer, { at }) => readSync(fd, buffer, 0, buffer.length, at),
    write: (data, { at }) => writeSync(fd, data, 0, data.length, at),
    getSize: () => fstatSync(fd).size,
    truncate: (size) => ftruncateSync(fd, size),
    flush: () => fdatasyncSync(fd),
    close: () => closeSync(fd),
  };
}

/** A mount on /home: see web/jarvis/mount.js. One program at a time. @returns {import("./types.js").Mount} */
export function storeMount(dir) {
  mkdirSync(dir, { recursive: true });
  const store = new Store({ data: open(`${dir}/data`), logs: [open(`${dir}/log.0`), open(`${dir}/log.1`)] });
  const server = new Server(store);
  let last = Promise.resolve();
  return { tag: "/home:own", request: (message) => (last = last.then(() => server.handle(message))) };
}
