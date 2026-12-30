# Local workspace server

`ergodis-serve` serves every Ergodis browser page from one local port: the
browser examples, campaign controls and bundle inspector, a read-only view of native campaign
runs, a shared navigation bar, and any pages added by site extensions.

```sh
nix run path:./nix#wasm-build        # once, and after browser-package changes
nix run path:./nix#serve             # http://127.0.0.1:8765/
nix run path:./nix#serve -- --port 9000 --runs ~/campaign-runs --site path/to/site
```

The server binds to `127.0.0.1` by default. `--host 0.0.0.0` exposes the
workspace to the network; use it only on a network you trust. It accepts only
`GET` and `HEAD` requests without a body, refuses path traversal, and sends
`Cross-Origin-Opener-Policy: same-origin` and
`Cross-Origin-Embedder-Policy: require-corp` on every response, so pages that
use shared-memory WebAssembly threads work anywhere in the workspace.

On startup the server prints its address and any setup warnings, such as a
browser package older than its Rust sources. The same warnings appear on the
home page and behind the warning marker in the navigation bar.

## Options

| Option              | Meaning                                                                          |
|---------------------|----------------------------------------------------------------------------------|
| `--port PORT`       | Listening port; default 8765, and 0 picks a free port                            |
| `--host ADDRESS`    | Bind address; default `127.0.0.1`                                                |
| `--site DIR`        | Site extension directory holding `site.json`; repeatable                         |
| `--runs DIR`        | Run directory, or a directory of run directories; repeatable                     |
| `--www DIR`         | Browser package served at `/core/`; defaults to this checkout's `wasm/www`       |
| `--request-log FILE` | Append one JSON line per request path, without the query string                 |

When no `--runs` option is given, `$ERGODIS_RUN_ROOT` is used if set.

## Routes

| Route                       | Content                                                                 |
|-----------------------------|-------------------------------------------------------------------------|
| `/`                         | Home: setup warnings, native runs and every page by section             |
| `/core/…`                   | The browser package (`wasm/www`)                                        |
| `/runs/`, `/runs/RUN`       | Native run list and one run's status and ledger, updated live           |
| `/sections/ID`              | Index of a navigation section: `campaigns`, `examples` or `library`     |
| `/api/nav`                  | Navigation sections, per-run views, sites and warnings as JSON          |
| `/api/runs`, `/api/runs/RUN` | Run summaries; one run's status and recent ledger lines                |
| `/api/runs/RUN/events`      | Server-Sent Events: `snapshot`, then `ledger` and `status` updates      |
| `/_assets/REVISION/…`       | Any static asset, cached immutably while the revision is current        |
| `/modules/FAMILY/…`         | Provider module packages declared by a site                             |

## Native runs

A run directory is one created by `ergodis-campaign`: it holds the control
`manifest.json` and an append-only `ledger.jsonl`. Each `--runs` directory may
be a run directory itself or hold run directories up to two levels down. A
run's identifier is its path below that directory with `/` replaced by `.`.

The server reads status through the run's control socket with the read-only
`status` request and never sends a request that changes campaign state. A run
whose controller does not answer is shown as stopped, with its saved ledger.
Ledger reads are bounded to the most recent part of the file, and a partially
written final line is held back until it is complete.

## Asset revisions

The asset revision is a digest of the identity (inode, size and modification
time) of every served static input. Pages reference static assets through
`/_assets/REVISION/PATH`: the server rewrites quoted absolute asset URLs in
HTML, and in scripts served from the revision namespace, so relative imports
inherit it. While the revision is current those responses are immutable; once
any input changes, requests for the old revision receive `409 Conflict`, so a
page never mixes assets from two builds. Other responses carry an `ETag` and
`Cache-Control: no-cache`.

## Site extensions

A site extension adds pages and data without the server knowing anything about
their content. It is a directory holding `site.json`. A path may start with
`${NAME:-default}`, which takes environment variable `NAME` or the default; a
leading `~/` then resolves against `$HOME`, and a relative path against the site
directory.

```json
{
  "schema": "ergodis-site-v1",
  "name": "example",
  "title": "Example workspace",
  "mounts": [
    {"prefix": "/", "dir": "web", "files": ["app.mjs", "worker.mjs"]},
    {"prefix": "/docs/", "dir": "docs"}
  ],
  "pages": [
    {"route": "/app", "file": "web/app.html", "title": "App", "section": "examples",
     "group": "Applications", "summary": "One line shown in the navigation"},
    {"route": "/detail/{run}", "title": "Run detail", "summary": "Shown on each run page"}
  ],
  "modules": {"dir": "~/.cache/example/modules", "families": ["alpha"]},
  "runtimes": [{"family": "alpha", "dir": "~/.cache/example/runtimes/alpha"}],
  "data": [
    {"route": "/data/fixed.json", "file": "data/fixed.json"},
    {"route": "/data/table.json", "command": ["python3", "table.py"], "inputs": ["data/table.csv"]},
    {"route": "/detail/{run}", "command": ["python3", "detail.py", "{run_dir}"],
     "content_type": "text/html; charset=utf-8", "ttl_ms": 1000}
  ],
  "preload": {"module": "/preload.mjs"},
  "lan_prelude": {"module": "/network-shim.mjs", "exclude": ["/vendor/"]},
  "setup": "Build the modules with `./build.sh`.",
  "problems": {"alpha-small": {"title": "Small alpha instance", "summary": "One line shown under the title"}},
  "trails": {"/old-alpha": {"section": "demos", "group": "Alpha"}},
  "redirects": {"/first-alpha": "/app"}
}
```

| Field         | Meaning                                                                                                    |
|---------------|------------------------------------------------------------------------------------------------------------|
| `mounts`      | Static directories under a URL prefix. With `files`, only those relative paths are served; without it, any file inside the directory is, and symbolic links that leave it are refused. |
| `pages`       | Navigation entries. A page with `file` is served at `route`. A page without `file` names a route served by a mount or data route. A route containing `{run}` is a view of each run, listed on run pages instead of in a section; the first such view is where runs open, and a file page with route parameters is served for every binding. Sections are `campaigns`, `examples` and `library`, each with an index page at `/sections/ID`; `group` places a page under a heading within its section, and `order` (default 100; the server's own pages use 50) sorts pages within it, lower first; a page without a section is served but not listed. `shell: false` omits the navigation. |
| `modules`     | Provider module packages: `DIR/FAMILY-wasm/` holding `manifest.json`, `LEGAL-NOTICE.txt` and a content-named `SHA256.wasm`, served under `/modules/FAMILY/`. |
| `runtimes`    | Threaded runtime directories, served under `/FAMILY-thread-runtime/`. Only `manifest.json` and the paths its `assets` list names are served. |
| `data`        | Dynamic routes, each with exactly one of `file` or `command`. |
| `preload`     | A module the server adds to the site's pages, together with a JSON list (`#ergodis-preload-assets`) of revisioned assets the page may warm. |
| `lan_prelude` | A module imported at the top of every served script when the server binds beyond loopback, except the module itself and paths under `exclude`. |
| `setup`       | Text appended to the site's setup warnings, such as how to build missing modules. |
| `problems`    | Display titles for native run problem identifiers, with an optional summary. The home page shows the title above the run and keeps the identifier as a fact; an untitled problem is shown as a native campaign run. Two sites may not title the same identifier. |
| `trails`      | The section and group that a page belongs to when no shown section lists it, by route. Its breadcrumbs then lead back to them. |
| `redirects`   | New addresses of replaced pages, by old route; a new address may end in the `#part` of the page to open. The server answers the old address with a temporary redirect that keeps the query, and leaves it out of the navigation. A site may also redirect a page of the browser package, such as `/core/repair.html`; the package's other files stay served. |

### Data routes

A file route serves a file. A command route runs its argument vector
directly, without a shell, in the site directory with standard input closed,
and serves its standard output. Route parameters are whole path segments
written `{name}`; their values are restricted to letters, digits, `-`, `_`
and `.`, and replace `{name}` inside arguments. A `{run}` parameter must name a
known run, and `{run_dir}` is then available too. Commands receive the run
directories in `ERGODIS_SERVE_RUN_ROOTS`.

| Field          | Default            | Meaning                                                              |
|----------------|--------------------|----------------------------------------------------------------------|
| `content_type` | from the file name, or JSON | Response media type                                         |
| `timeout_ms`   | 30000              | The command is killed at this deadline and the response is 504      |
| `max_bytes`    | 32 MiB             | Larger output is refused with 502                                    |
| `ttl_ms`       | 0                  | Reuse a command's output for this long                              |
| `inputs`       | none               | Files the output depends on; output is reused until one changes     |

A command that exits unsuccessfully produces 502 with the end of its standard
error. A file route, or a command route with `inputs`, no `ttl_ms` and no
parameters, depends only on its files: it takes part in the asset revision and
is served from the revision namespace like a static asset. HTML from a command
route receives the navigation bar and the site's preload list.

Two sites may not claim the same route, module family or runtime family, and
sites may not claim `/`, `/favicon.ico` or routes under `/core/`, `/_shell/`,
`/_assets/`, `/api/`, `/runs/` or `/modules/`. The server refuses to start
when they do.
