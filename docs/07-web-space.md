# MOHAN in the browser (Hugging Face Space)

**Live (private):** https://huggingface.co/spaces/drtejassheth/MOHAN — a *static* Space, like RADHA's.

## How it works

Hugging Face now charges (PRO) for Spaces that run a server, so MOHAN runs entirely in the visitor's browser:

| Part | Desktop app | Web (Space) |
| --- | --- | --- |
| Screens | `mohan-desktop` (Dioxus desktop) | the same crate compiled to WebAssembly |
| Server | `mohan-api` over HTTP | the same `mohan-api` router compiled into the page; requests go in-process (`mohan_api::browser::handle`) |
| Database | PostgreSQL (embedded or `DATABASE_URL`) | PGlite — PostgreSQL compiled to WebAssembly — stored in the browser's IndexedDB |

Every rule, migration, audit entry, outbox event and permission check is the same code as on the desktop.
The SQL is unchanged: parameters are passed as PostgreSQL text exactly as `tokio-postgres` does.

- **Each browser is its own hospital.** Data is saved in that browser only; nothing is uploaded and nobody
  else sees it. Another browser or device starts with a fresh synthetic hospital.
- **No password** (as on the desktop during development). Safe here because each visitor's data is private
  to their own browser.
- **One request at a time.** There is one database connection, so the in-page server serialises requests and
  rolls back any transaction a request leaves open.
- **Start-up:** the first visit creates and seeds the database (a few seconds); later visits open in under a
  second. Seeding re-runs only when the seed data changes (fingerprint in `browser_meta`).

## Private Space: how the app's files are loaded

In a private Space the app runs in a frame on huggingface.co, while its files come from `hf.space`, another
site. Hugging Face lets the first page in with a one-time sign-in code in its address (`?__sign=…`) and a
sign-in cookie, but browsers do not send that cookie from inside another site's frame. So the page loaded and
every other file was refused (HTTP 401), and the app stayed on "Opening…".

`index.html` therefore loads everything itself: it fetches each file with the sign-in code added, runs the
JavaScript modules from in-memory copies (following their imports), and hands PGlite its engine files
directly (`pgliteWasmModule`, `initdbWasmModule`, `fsBundle`, via `globalThis.mohanLoader` in `pg.js`).
Public Spaces and local copies have no code to add and load the same way. If a browser still blocks it, the
page shows the reason and an **Open MOHAN in a new tab** button.

Checked with a local imitation of a private Space framed by another site (the old page reproduced the stuck
"Opening…"; the new one opens), and as a plain public site.

## Visibility

The Space was created **private**: only the owner, signed in to Hugging Face, can open it — through
huggingface.co/spaces/drtejassheth/MOHAN. Making it public is safe in the sense above (each visitor gets their
own synthetic hospital), but anyone could then type real patient details into their own copy.

## Build and publish

```bash
sh scripts/build-space.sh /path/to/space-folder
```

Needs once: `rustup target add wasm32-unknown-unknown`, `cargo install wasm-bindgen-cli --version <wasm-bindgen
version in Cargo.lock> --locked`, and npm (fetches PGlite 0.5.16). The folder then holds `index.html`, the app
(`mohan-desktop.js`, `mohan-desktop_bg.wasm`, `snippets/`), `pglite/` and the Space `README.md`. Upload it with
the Hugging Face uploader (`huggingface_hub.HfApi().upload_folder(repo_id="drtejassheth/MOHAN",
repo_type="space", folder_path=...)`), which stores the `.wasm` files with Hugging Face's large-file storage.

## Code

- `crates/mohan-api/src/browser.rs` — start-up (open, migrate, seed, outbox relay) and `handle()`.
- `crates/mohan-api/src/db/browser.rs` + `crates/mohan-api/js/pg.js` — the PGlite database backend.
- `crates/mohan-desktop/src/platform.rs` — timers, small storage (files on desktop, browser storage on the web),
  saving a file (save dialog / download).
- `crates/mohan-desktop/src/api.rs` — `transport()`: HTTP on the desktop, in-page server on the web.

## Not checked yet

- The live private Space in the owner's own signed-in browser (checked with a local imitation instead).
- Opening a `.radha` file and saving one back in the web version (browser file picker and download).
- Browsers other than Chromium-based ones (Safari, Firefox).
