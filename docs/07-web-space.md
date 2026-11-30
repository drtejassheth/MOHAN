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

- Opening a `.radha` file and saving one back in the web version (browser file picker and download).
- Browsers other than Chromium-based ones (Safari, Firefox).
