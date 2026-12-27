// The "files" menu of web/index.html, for what web/jarvis/files.js keeps and connects. A page
// of your own can use web/jarvis/files.js without this.
import { browserFiles, canPickFolders, discardBrowserFiles, PickedFolders } from "./jarvis/files.js";

const STYLE = `
  .files { position: absolute; top: .2rem; right: .5rem; z-index: 1; }
  .files > summary { cursor: pointer; text-align: right; }
  .files > div { background: Canvas; color: CanvasText; border: 1px solid GrayText; padding: .5rem .75rem; max-width: 24rem; }
  .files p { margin: .25rem 0; }
  .files ul { margin: .25rem 0; padding: 0; list-style: none; }
`;
const element = (tag, properties = {}, ...children) => {
  const e = Object.assign(document.createElement(tag), properties);
  e.append(...children);
  return e;
};
const size = (n) => (n < 1e6 ? `${Math.ceil(n / 1000)} kB` : `${(n / 1e6).toFixed(1)} MB`);

/**
 * Opens what there is, and makes the menu. `taken` are the paths of the other mounts,
 * which come first.
 * @returns {Promise<{mounts: object[], menu: HTMLElement, warning?: string, stop: (f: () => void) => void}>}
 *   `warning` says why /home is not kept. Give `stop` what stops the machine.
 */
export async function pageFiles(taken = []) {
  const free = (path) => !taken.some((tag) => tag.replace(/:(ro|own)$/, "") === path);
  let [home, folders, warning, damaged] = [];
  let stop = () => {};
  if (free("/home"))
    try {
      home = await browserFiles();
    } catch (e) {
      damaged = /damaged/.test(e.message);
      warning = `files in /home will not be kept: ${e.message}`;
    }
  if (canPickFolders() && free("/media"))
    try {
      folders = await PickedFolders.open();
    } catch (e) {
      console.error("jarvis: folders:", e);
    }

  const body = element("div");
  const problem = element("p", { role: "alert" });
  /** A button whose errors show. */
  const button = (textContent, f) =>
    element("button", { type: "button", textContent, async onclick() {
      problem.textContent = "";
      try {
        await f();
      } catch (e) {
        problem.textContent = String(e.message ?? e);
      }
      await draw();
    } });

  async function drawHome() {
    if (!home) return warning ? [element("p", { textContent: warning }), ...(damaged ? [button("Delete them", () => remove(discardBrowserFiles))] : [])] : [];
    const { bytes, files } = await home.usage();
    const kept = await navigator.storage.persisted();
    return [
      element("p", { textContent: `/home is kept in this browser: ${files} ${files === 1 ? "file" : "files"}, ${size(bytes)}.` +
        (kept ? "" : " The browser may delete it when the disk gets full.") }),
      button("Download as .tar", download),
      " ",
      button("Delete all", () => remove(() => home.remove())),
      ...(kept ? [] : [" ", button("Ask the browser to keep it", async () => {
        if (!(await navigator.storage.persist())) problem.textContent = "The browser did not agree.";
      })]),
    ];
  }
  async function download() {
    const href = URL.createObjectURL(await home.archive());
    element("a", { href, download: "jarvis-home.tar" }).click();
    setTimeout(() => URL.revokeObjectURL(href), 60_000);
  }
  async function remove(f) {
    if (!confirm("Delete everything that jarvis keeps in /home, for good? This stops the machine and starts it again.")) return;
    stop();
    await f();
    location.reload();
  }

  const readOnly = element("input", { type: "checkbox" });
  function drawFolders() {
    if (!folders) return [];
    const list = folders.list().map((f) =>
      element("li", {}, `/media/${f.name}${f.readOnly ? ", read-only" : ""} `,
        ...(f.connected ? [] : [button("Allow again", () => folders.connect(f.name)), " "]),
        button("Remove", () => folders.forget(f.name))));
    return [
      element("p", { textContent: list.length ? "Folders of this computer:" : "A folder of this computer can be in /media." }),
      element("ul", {}, ...list),
      button("Add a folder", () => folders.pick({ readOnly: readOnly.checked })),
      " ",
      element("label", {}, readOnly, " read-only"),
      ...(folders.unsaved ? [element("p", { textContent: `Saving ${folders.unsaved} ${folders.unsaved === 1 ? "file" : "files"}. Keep the page open.` })] : []),
    ];
  }

  const summary = element("summary");
  const menu = element("details", { className: "files" }, element("style", { textContent: STYLE }), summary, body);
  let drawing;
  async function draw() {
    const waits = folders?.list().some((f) => !f.connected);
    summary.textContent = folders?.unsaved ? "files: saving" : warning || waits ? "files (!)" : "files";
    if (!menu.open) return;
    // Only the latest counts.
    const mine = (drawing = {});
    const parts = [...(await drawHome().catch((e) => [element("p", { textContent: String(e.message ?? e) })])), ...drawFolders()];
    if (drawing === mine) body.replaceChildren(...parts, problem);
  }
  menu.ontoggle = draw;
  if (folders)
    folders.onChange = (error) => {
      if (error) problem.textContent = `Not saved: ${error}`;
      draw();
    };
  draw();
  menu.hidden = !home && !folders && !warning;
  return { mounts: [home, folders].filter(Boolean), menu, warning, stop: (f) => (stop = f) };
}
