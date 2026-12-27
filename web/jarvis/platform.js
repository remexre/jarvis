// What differs between a browser and Node: workers, how to talk to them, and files. There is no
// `import` of Node's modules here, so that bundlers for the browser have nothing to trip over.

/** @type {any} */
const node = typeof window === "undefined" ? /** @type {any} */ (globalThis).process?.getBuiltinModule : undefined;
const threads = node?.("node:worker_threads");

export const isNode = node !== undefined;
/** Node's modules, there. @type {(name: string) => any} */
export const builtin = (name) => node(name);

/**
 * What to make a worker with. Bundlers only find the file of a worker if it says
 * `new Worker(new URL("./file.js", import.meta.url), { type: "module" })` where one is made.
 * @type {typeof globalThis.Worker}
 */
export const Worker = isNode ? threads.Worker : globalThis.Worker;

/**
 * `on(data)` gets the messages of a new worker, and `fail(error)` its end.
 * @param {any} w
 * @param {string} name of its file
 * @param {(data: any) => void} on
 * @param {(error: Error) => void} fail
 */
export function listen(w, name, on, fail) {
  if (isNode) {
    w.on("message", on);
    w.on("error", fail);
    w.on("exit", (code) => fail(new Error(`the worker exited with ${code}`)));
  } else {
    w.onmessage = (e) => on(e.data);
    w.onerror = (e) => {
      e.preventDefault?.();
      // No message means that it never ran.
      fail(new Error(e.message ?? `${name} did not load. Does it come as JavaScript, and with the same Cross-Origin-Embedder-Policy as the page?`));
    };
  }
  return w;
}

/** Inside a worker: messages from whoever started it, and a way to answer. */
export function onParentMessage(f) {
  if (isNode) threads.parentPort.on("message", f);
  else addEventListener("message", (e) => f(e.data));
}
/** @type {(message: any, transfer?: Transferable[]) => void} */
export const toParent = isNode
  ? (m, transfer) => threads.parentPort.postMessage(m, transfer)
  : (m, transfer) => /** @type {any} */ (globalThis).postMessage(m, transfer);
