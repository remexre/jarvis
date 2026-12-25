// What differs between a browser and Node: how to make workers and talk to them.

const node = globalThis.process?.versions?.node !== undefined && typeof window === "undefined";
const threads = node ? await import("node:worker_threads") : undefined;

export const isNode = node;

/** Starts a module worker. `on(data)` gets its messages, `fail(error)` its end. */
export function startWorker(url, on, fail) {
  const w = node ? new threads.Worker(url) : new Worker(url, { type: "module" });
  if (node) {
    w.on("message", on);
    w.on("error", fail);
    w.on("exit", (code) => fail(new Error(`the worker exited with ${code}`)));
  } else {
    w.onmessage = (e) => on(e.data);
    w.onerror = (e) => {
      e.preventDefault?.();
      // No message means that it never ran.
      fail(new Error(e.message ?? `${url} did not load. Does it come as JavaScript, and with the same Cross-Origin-Embedder-Policy as the page?`));
    };
  }
  return w;
}

/** Inside a worker: messages from whoever started it, and a way to answer. */
export function onParentMessage(f) {
  if (node) threads.parentPort.on("message", f);
  else addEventListener("message", (e) => f(e.data));
}
export const toParent = node
  ? (m, transfer) => threads.parentPort.postMessage(m, transfer)
  : (m, transfer) => globalThis.postMessage(m, transfer);
