# jarvis from any web server

Everything that the page needs can be one directory of plain files, for a server that knows
nothing of it: no code there, no special headers, below any path.

```sh
nix build .#jarvis-static                                  # in result/
node scripts/build-static.mjs                              # or in target/static, from what is in target/
python3 -m http.server -d result --bind 127.0.0.1 8000     # a server as plain as they come
cp -rL --no-preserve=mode result somewhere                 # to copy it from the Nix store
```

Only [directories of a server's computer](host-files.md) are missing, which need
`web/serve.js`. `/home` and `/media` work, since [the browser keeps
them](browser-files.md).

## Shared memory

jarvis needs shared memory, and browsers give that only to a page that came with two
headers:

```
Cross-Origin-Opener-Policy: same-origin
Cross-Origin-Embedder-Policy: require-corp
```

Send them with everything if the host lets you. Netlify and Cloudflare Pages read them from
a file `_headers` at the top of the site:

```
/*
  Cross-Origin-Opener-Policy: same-origin
  Cross-Origin-Embedder-Policy: require-corp
```

**If the host cannot send them,** as GitHub Pages cannot, a service worker does it in the
browser, `isolate-worker.js`. On a first visit, the page has no headers yet. It installs the
service worker and loads itself again, before it fetches anything large. From then on the
headers are there at once. The service worker adds them to pages and to the scripts of
workers in its own directory or below. Everything else goes past it. When its file is gone
from the server, it removes itself, so that it does not stay with whatever you serve at
`localhost:8000` next.

**If neither works,** the page says why, instead of waiting for ever:

| Where | |
|---|---|
| Plain `http` from another computer | Never works, headers or not: it takes `https`, or `localhost` |
| In a frame | Works only if the page around it has the headers too. No service worker can help there |
| A browser without service workers | Needs the headers. Firefox has had them in private windows since version 139 |
| Opened as a file | Never works: browsers load no modules from files |

## All pages on one server

`nix run .#all` serves jarvis's own page and those of all [examples](../examples), with a page in
front that links to them, on port 8000 and to this computer only. It is all static files, so nobody
who comes there gets at anything of the server's. For others, put something in front that does
`https`, which browsers insist on. With nginx, this is enough:

```nginx
server {
  listen 443 ssl;
  http2 on;
  server_name jarvis.example.com;
  ssl_certificate /path/to/fullchain.pem;
  ssl_certificate_key /path/to/key.pem;

  location / {
    proxy_pass http://127.0.0.1:8000;
  }
}
```

On NixOS, it is

```nix
services.nginx.virtualHosts."jarvis.example.com" = {
  enableACME = true;
  forceSSL = true;
  locations."/".proxyPass = "http://127.0.0.1:8000";
};
```

- **Do not add the two headers there again.** They come through as they are, and a browser that gets
  one of them twice ignores it. `Cache-Control` comes through too.
- **No limit of nginx's is in the way.** The largest file is 2.2 MB, and nobody sends any.
- **If nginx is on another computer,** the pages have to be served to that one:
  `nix run .#all -- --interfaces 192.0.2.7`, with this computer's address on the network between
  them, or `0.0.0.0` for all networks. On NixOS, the firewall has to let port 8000 through as well.
  What is behind `--` goes to miniserve: `--port 8001` is another port, and `--route-prefix` puts
  everything below a path.

**What the pages share.** All files are in one directory, so a browser that has been to one page has
nearly all of the next. Each page boots a machine of its own, and several can be open at once. Only
the terminal's page keeps files, so `/home` there is in none of the others.

**A new example** in `examples/` is there by itself, with its flake's `description` as its line and
its page's `<title>` as its name. The build fails if it has no description, or a file with the
same name as one of another page and something else in it. `images` and `jarvis` are such names,
so an example with images of its own calls them something else, as `examples/env` does. And the check
fails until `web/check-all.js` knows how to try the page.

`nix build .#all` is something else: every package. The directory with the pages is
`nix build .#jarvis-all.site`, for a server that sends the headers itself.

## In a page of your own

`boot()` ([embedding.md](embedding.md)) never installs a service worker and never loads your
page again. On a host without the headers it fails and says so. If you want the service
worker, call `isolate()` before anything else in the page:

```js
import { boot, isolate } from "jarvis";
await isolate({ worker: "isolate-worker.js" });
```

It returns at once if the page has shared memory. A service worker serves only what is in its
own directory or below, so its file has to be in one that has both the page and jarvis. If
jarvis is in `jarvis/` beside the page, put a file with one line there too:

```js
importScripts("jarvis/isolate-worker.js");
```

- **All pages down there get the headers,** with their side effects: images, scripts and
  frames from other origins load only if those agree.
- **If your site has a service worker already** in that directory, `isolate()` leaves it alone
  and fails. Have yours set the two headers, on answers to requests whose `mode` is
  `"navigate"` or whose `destination` is `"worker"`, as `web/isolate-worker.js` does. One for
  a directory further up is not in the way, but pages that call `isolate()` then belong to
  the new one.

## What a server has to do

- **Send the files** as they are. `.html`, `.js` and `.css` have to come with their usual
  types, and no server gets those wrong. No other type matters.
- **Nothing for the compiled code.** The hart compiles hot code of the guest in the browser
  ([speed.md](speed.md)), and that asks the server for nothing. A `Content-Security-Policy`
  has to allow `'wasm-unsafe-eval'`, as it does for any wasm. If the browser refuses to
  compile more while the guest runs, the hart interprets the rest, only slower.
- Nothing asks for parts of files, or relies on a 404. A server may also pass off the pieces
  of the disks, which are `.gz` files, as compressed answers.
- **Compression** by the host is not needed. The kernel, the firmware, the root filesystem and
  the two wasm files are packed with zstd here, under their usual names, and the page unpacks
  them. So `jarvis-run` cannot use the ones in `images/`.

## Size, and what hosts allow

325 files, 95.7 MB, on December 26, 2026. 44 MB of that is the compiler's disk, and 33 MB the
one with vim, tmux, git and the smaller programs. The largest file is the kernel, 2.1 MB. Up to
the first prompt in Firefox 162, a visit takes

| | Fetched | From this computer | At 20 Mbit/s |
|---|---|---|---|
| As it is | 10.0 MB | 2.0 s | 6.1 s |
| Without zstd | 29.0 MB | 2.2 s | 13.6 s |

The first program that somebody compiles fetches another 40 MB.

Of the 10.0 MB, 4.9 MB are from the disk with bash and doas, and 1.3 MB the beginnings of the
other disks, where their tables of files are. What is packed is 3.2 MB in place of 22.3 MB.
With gzip, which browsers can unpack themselves, it would be 4.1 MB.

No browser lets a page use its own zstd yet, so `web/jarvis/fzstd.js` does it: fzstd, 26 KB of
JavaScript that is fetched only if something is packed. It takes a tenth of a second or two.

| | Limits, as their documentation has them |
|---|---|
| GitHub Pages | 1 GB for a site, 100 MiB for a file in git, and a soft limit of 100 GB of traffic a month, which is about 10,000 first visits |
| Cloudflare Pages | 25 MiB for a file, and 20,000 files in the free plan |

On GitHub Pages, all of a user's projects are one site to the browser, `NAME.github.io`. So
their pages could read each other's `/home`, and two copies of jarvis there would share one.

The images contain Linux, BusyBox, bash and other programs under the GPL, so whoever puts
them on the web has to offer their source too.

## What has been checked

`scripts/check-static.sh` boots the directory in Firefox 162 from a server that is as
unhelpful as it can be (`web/static-server.js`), and runs programs from the disks and a
JavaScript process, with files in `/home` from one visit to the next:

- with the headers, at the top of a site, without a service worker,
- without them, in a subdirectory, on a first visit, a second one, after a reload that goes
  past caches, and in a private window,
- in a page above jarvis's directory, with a service worker beside it.

It also checks each of the messages above, that nothing touches a service worker that is not
ours, and that ours leaves. `nix build .#checks.x86_64-linux.static-firefox` is the same, and with
`$CHROMIUM` it passes in Chromium 159.

The other tests of the page can use the directory too: with `SITE=target/static`,
`check-js.sh firefox`, `check-page.sh firefox`, `check-sets.sh firefox`, `check-terminal.sh`
and `check-files.sh home` pass on it, without the headers and in a subdirectory. By hand,
once: Python's `http.server`, nginx 1.30 as it comes, and darkhttpd.

`web/check-all.js` opens every page of `nix run .#all` in Firefox 162, through nginx 1.30 with
`https`, HTTP/2 and another hostname than `localhost`, with the server block above. It uses each,
and leaves it open while it goes to the next. A second tab with the terminal says that the first has
`/home`, and the files are there again on the next visit. Nothing was missing, and no file was
downloaded twice. The check is `all-firefox`. By hand, once: all pages 360 pixels wide.

Not checked: any real host, a certificate that somebody vouches for, a slow or broken connection,
a phone, and Safari.
