// A web server that knows nothing of jarvis, for tests: it sends the files of a
// directory, below any path, and is as unhelpful as it is told to be.
//   node web/static-server.mjs DIR [OPTIONS as JSON]
import { createReadStream, statSync } from "node:fs";
import { createServer } from "node:http";
import { pathToFileURL } from "node:url";

const TYPES = { html: "text/html", css: "text/css", js: "text/javascript" };
const HEADERS = { "Cross-Origin-Opener-Policy": "same-origin", "Cross-Origin-Embedder-Policy": "require-corp" };

/**
 * @param {string} dir
 * @param {object} [o]
 * @param {string} [o.at] where its files are, such as "/foo/"
 * @param {"all" | "pages" | "none"} [o.headers] what gets those for shared memory
 * @param {number | string} [o.missing] the status for a file that is not there, or
 *   "index" for the index page and 200, as hosts for single-page apps do
 * @param {boolean} [o.unpack] says of .gz files that they are compressed answers
 * @param {Record<string, string>} [o.pages] more files, by their paths, with their text
 * @returns {Promise<{url: string, requests: {path, status, range}[], gone: Set<string>, close()}>}
 *   the paths in `gone` are not there any more
 */
export async function serveStatic(dir, { at = "/", headers = "none", missing = 404, unpack = false, pages = {} } = {}) {
  const requests = [];
  const gone = new Set();
  const server = createServer((req, res) => {
    const path = decodeURIComponent(req.url.replace(/[?#].*/, ""));
    const reply = (status, name, body) => {
      const ext = /\.(\w+)$/.exec(name)?.[1];
      requests.push({ path, status, range: req.headers.range });
      res.writeHead(status, {
        "Cache-Control": "max-age=600",
        // Nothing for what it does not know, .mjs and .wasm among them.
        ...(TYPES[ext] && { "Content-Type": TYPES[ext] }),
        ...(unpack && ext === "gz" && { "Content-Encoding": "gzip" }),
        ...((headers === "all" || (headers === "pages" && ext === "html")) && HEADERS),
      });
      typeof body === "string" ? res.end(body) : body.pipe(res);
    };
    if (pages[path] !== undefined) return reply(200, path, pages[path]);
    const file = (name) => {
      const f = `${dir}/${name}`;
      return name.split("/").includes("..") || !statSync(f, { throwIfNoEntry: false })?.isFile() ? undefined : createReadStream(f);
    };
    const name = path.startsWith(at) && !gone.has(path) ? path.slice(at.length) || "index.html" : "..";
    const body = file(name);
    if (body) reply(200, name, body);
    else if (missing === "index") reply(200, "index.html", file("index.html"));
    else reply(missing, "error.html", "<h1>There is nothing here</h1>");
  });
  await new Promise((done) => server.listen(0, "127.0.0.1", done));
  return {
    url: `http://127.0.0.1:${server.address().port}${at}`,
    requests,
    gone,
    close: () => (server.closeAllConnections(), server.close()),
  };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
  const { url } = await serveStatic(process.argv[2], JSON.parse(process.argv[3] ?? "{}"));
  console.log(url);
}
