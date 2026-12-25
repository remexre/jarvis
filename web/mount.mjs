// Where the guest's mounts come from. A mount is an object with a `tag`, which is the
// path that the guest mounts it on, with ":ro" after it if it is read-only, or ":own"
// if only this guest changes what is in it, and
// `request(message)`, which returns a promise of the answer to a 9P2000.L message.
// docs/host-files.md has the rest.

/** The mounts that web/serve.mjs offers, if any: directories of this computer. */
export async function serverMounts(url) {
  const r = await fetch(url);
  if (r.status === 404) return [];
  if (!r.ok) throw new Error(`${r.url}: ${r.status}`);
  return (await r.json()).map(({ tag, path }) => socketMount(tag, new URL(path, r.url).href.replace(/^http/, "ws")));
}

function socketMount(tag, url) {
  const socket = new WebSocket(url);
  socket.binaryType = "arraybuffer";
  const opened = new Promise((done) => (socket.onopen = done));
  return ordered(tag, async (message) => (await opened, socket.send(message)), (answer, end) => {
    socket.onmessage = (e) => answer(new Uint8Array(e.data));
    socket.onclose = () => end("the connection to the server is gone");
  });
}

/**
 * A mount whose server answers messages one after the other: `send(message)` sends
 * one, and `listen(answer, end)` is given what to call with each answer, and with
 * the reason when there will be no more.
 */
export function ordered(tag, send, listen) {
  const waiting = [];
  let gone;
  listen(
    (answer) => waiting.shift()?.done(answer),
    (why) => {
      gone = new Error(why);
      for (const w of waiting.splice(0)) w.fail(gone);
    },
  );
  return {
    tag,
    request: (message) =>
      new Promise((done, fail) => {
        if (gone) return fail(gone);
        waiting.push({ done, fail });
        send(message);
      }),
  };
}

/** What to answer a message with when there is no answer: an I/O error. */
export function ioError(message) {
  const answer = new Uint8Array(11);
  answer.set([11, 0, 0, 0, 7, message[5], message[6], 5]);
  return answer;
}
