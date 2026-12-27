// The server's end of a WebSocket, for Node, which has only the other one. Whole
// binary messages, with no extensions.
import { createHash } from "node:crypto";

/**
 * Accepts an upgrade that has been checked already. `socket` and `head` are what
 * Node's "upgrade" event gives. Returns `{ send(bytes), close() }`.
 */
export function accept(req, socket, head, { onMessage, onClose, max = 1 << 20 }) {
  const key = createHash("sha1").update(`${req.headers["sec-websocket-key"]}258EAFA5-E914-47DA-95CA-C5AB0DC85B11`);
  socket.write(
    "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n" +
      `Sec-WebSocket-Accept: ${key.digest("base64")}\r\n\r\n`,
  );
  socket.setNoDelay(true);

  const frame = (op, data) => {
    const n = data.length;
    const size = n < 126 ? [n] : n < 65536 ? [126, n >> 8, n & 255] : [127, 0, 0, 0, 0, n >>> 24, (n >> 16) & 255, (n >> 8) & 255, n & 255];
    socket.write(Buffer.concat([Buffer.from([0x80 | op, ...size]), data]));
  };
  let open = true;
  const close = () => {
    if (!open) return;
    open = false;
    socket.destroy();
    onClose();
  };
  socket.on("close", close);
  socket.on("error", close);

  let got = head; // bytes that no frame has used yet
  let parts = []; // of a message in several frames
  const next = () => {
    if (got.length < 2) return false;
    const [a, b] = got;
    const short = b & 127;
    const at = short < 126 ? 2 : short === 126 ? 4 : 10;
    if (got.length < at + 4) return false;
    const len = short < 126 ? short : short === 126 ? got.readUInt16BE(2) : Number(got.readBigUInt64BE(2));
    // Browsers mask what they send. All else that is not a plain frame is an error.
    if (a & 0x70 || !(b & 128) || len + parts.reduce((n, p) => n + p.length, 0) > max) return close(), false;
    if (got.length < at + 4 + len) return false;
    const mask = got.subarray(at, at + 4);
    const data = Buffer.from(got.subarray(at + 4, at + 4 + len));
    for (let i = 0; i < len; i++) data[i] ^= mask[i & 3];
    got = got.subarray(at + 4 + len);
    const op = a & 15;
    if (op === 8) return close(), false;
    if (op === 9) frame(10, data);
    if (op > 2) return true;
    parts.push(data);
    if (a & 128) {
      const whole = parts.length === 1 ? data : Buffer.concat(parts);
      parts = [];
      onMessage(whole);
    }
    return true;
  };
  const take = (data) => {
    got = got.length ? Buffer.concat([got, data]) : data;
    while (open && next());
  };
  socket.on("data", take);
  if (head.length) take(Buffer.alloc(0));
  return { send: (data) => open && frame(2, data), close };
}
