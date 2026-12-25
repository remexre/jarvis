// Gets a page the shared memory that jarvis needs, on a host that does not send the
// headers for it. docs/static-hosting.md.

/** In the tab's storage while the page loads again. */
const TRIED = "jarvis isolate";

const fail = (why) => {
  throw new Error(`jarvis needs shared memory, and the browser does not give this page any. ${why}`);
};

/**
 * Returns at once if the page is cross-origin isolated. If not, it has a service worker
 * add the headers and loads the page again, so call it before anything else. Throws an
 * error that says why if that cannot work.
 * @param {object} [o]
 * @param {string | URL} [o.worker] web/isolate-worker.js, relative to the page. The page
 *   and jarvis's files have to be in its directory or below.
 */
export async function isolate({ worker = "isolate-worker.js" } = {}) {
  if (globalThis.crossOriginIsolated)
    try {
      return sessionStorage.removeItem(TRIED);
    } catch {
      return; // the browser gives the site no storage, and then this has none either
    }
  if (!/^https?:$/.test(location.protocol)) fail("It has to come from a web server.");
  if (!isSecureContext) fail("It has to come over https, or from localhost.");
  if (window !== window.top) fail("It is in a frame, and the page around it has to be cross-origin isolated too. It may work in a tab of its own.");
  const { serviceWorker } = navigator;
  if (!serviceWorker) fail("Its server does not send the headers for that, and this browser has no service workers to add them. Some do not in private windows.");

  const url = new URL(worker, document.baseURI);
  const scope = new URL(".", url).href;
  if (!location.href.startsWith(scope)) fail(`The service worker ${url} can only help pages in ${scope}.`);
  const other = await serviceWorker.getRegistration();
  const script = other && (other.active ?? other.waiting ?? other.installing)?.scriptURL;
  if (other?.scope === scope && script !== url.href)
    fail(`The site has a service worker of its own, ${script}, which has to add the headers: Cross-Origin-Opener-Policy and Cross-Origin-Embedder-Policy.`);
  if (sessionStorage.getItem(TRIED)) {
    sessionStorage.removeItem(TRIED);
    fail(`The service worker ${url} did not change that.`);
  }
  await serviceWorker.register(url).catch((e) => fail(`The service worker ${url} did not start: ${e.message}`));
  await serviceWorker.ready;
  sessionStorage.setItem(TRIED, "1");
  location.reload();
  return new Promise(() => {}); // the page is going
}
