// A service worker for hosts that cannot send the two headers that shared memory needs.
// It adds them to the pages and workers below its own directory, and touches nothing
// else. isolate() in web/jarvis/isolate.js registers it. It is a classic script, so that a
// file somewhere else can be just `importScripts("jarvis/isolate-worker.js")`.
addEventListener("fetch", (event) => {
  const { request } = event;
  if (request.mode === "navigate" || request.destination === "worker") event.respondWith(isolated(request));
  if (request.mode === "navigate") event.waitUntil(leave());
});

/** A service worker stays when its site goes, and localhost:8000 is many sites in turn. */
async function leave() {
  const r = await fetch(location.href, { cache: "no-cache" }).catch(() => undefined);
  if (r?.status === 404 || (r?.ok && !/javascript/.test(r.headers.get("Content-Type")))) await registration.unregister();
}

async function isolated(request) {
  const r = await fetch(request);
  // A redirect of a page. The browser follows it, and asks again.
  if (r.type === "opaqueredirect") return r;
  const headers = new Headers(r.headers);
  headers.set("Cross-Origin-Opener-Policy", "same-origin");
  headers.set("Cross-Origin-Embedder-Policy", "require-corp");
  return new Response(r.body, { status: r.status, statusText: r.statusText, headers });
}
