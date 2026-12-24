# Installers and automatic updates

MOHAN can be installed like any other program on Windows and Mac. The installed app needs nothing else:
it starts its own server and database, keeps its data in the person's own folder, and can keep itself up
to date from the project's [GitHub Releases](https://github.com/drtejassheth/MOHAN/releases/latest).

> Test version: synthetic data only, not for patient care. The installed app opens without a password,
> the same as a development build ([05-password-free-development.md](05-password-free-development.md)).

## Installing

| | Windows 10 / 11 | Mac (Apple Silicon and Intel, macOS 11+) |
| --- | --- | --- |
| Download | `MOHAN-<version>-windows-setup.exe` | `MOHAN-<version>-mac.dmg` |
| Install | Run it. No administrator password: it installs for you only, in `%LOCALAPPDATA%\Programs\MOHAN` | Open it and drag **MOHAN** to **Applications** |
| First open | Windows may say the publisher is unknown: **More info › Run anyway** | macOS says it cannot check the app: **System Settings › Privacy & Security › Open Anyway** |
| Update choice | The installer's **Updates** page | MOHAN asks once, the first time it opens |
| Data | `%LOCALAPPDATA%\MOHAN` | `~/Library/Application Support/MOHAN` |
| Remove | Settings › Apps › MOHAN › Uninstall (the data folder is kept) | Drag MOHAN to the Bin (the data folder is kept) |

The warnings on first open are there because the installers are not signed with a paid Microsoft or Apple
certificate. Nothing else is different; updates installed by MOHAN itself do not show them again.

The first start prepares the database. It downloads PostgreSQL once (about a minute, needs the internet);
after that MOHAN starts in a few seconds and works offline.

## Automatic updates

- **Where it is set.** On Windows the installer asks ("Update MOHAN automatically"). On a Mac, where a disk
  image has no option screens, MOHAN asks once in a bar under the top bar. Either way it can be changed any
  time in **IT and audit › Updates**.
- **On.** About a minute after MOHAN starts, and every six hours while it is open, it looks for a newer
  version. A newer version is downloaded in the background and checked. It is installed the next time
  MOHAN starts, or straight away if the person presses **Restart** in the "Update ready" bar.
  MOHAN never restarts by itself while someone is working.
- **Off.** Nothing is looked up or downloaded. **IT and audit › Updates › Check now** checks by hand, and
  **Download** / **Restart** install the version found.
- **What is checked.** The app reads `latest.json` from the latest GitHub Release over HTTPS. It lists each
  installer's file name, size and SHA-256. A download that does not match is discarded. A version that is
  not newer than the running one is ignored.
- **If an update cannot be installed** (for example the app is in a folder the person cannot write to),
  MOHAN tries twice, then leaves it and says so on the Updates page; the installer from the download page
  always works.

Command line, for IT: `MOHAN --version` prints the version; `MOHAN --update` checks, downloads and installs
in one go (exit code 0 when up to date or when the update has been handed over).

## How the installed app is put together

```
MOHAN.app/Contents/MacOS/        %LOCALAPPDATA%\Programs\MOHAN\
  MOHAN          the screens       MOHAN.exe
  mohan-server   the server        mohan-server.exe
```

- `MOHAN` is `mohan-desktop`; `mohan-server` is `mohan-api`, unchanged. When a `mohan-server` sits beside
  the app, the app starts it (`crates/mohan-desktop/src/server.rs`), with the database under the data
  folder, and starts it again if it stops. A developer build has no `mohan-server` beside it and behaves
  as before.
- The server is started with `MOHAN_STOP_WITH_PARENT=1`: it watches a pipe held by the app and shuts itself
  and the database down cleanly when the app closes, however it closes.
- If something already answers on port 4310 (a second MOHAN window, a developer's server) the app uses it.
- Server output goes to `logs/server.log` in the data folder (kept under 2 MB). If the server cannot
  start, the opening screen shows the reason from that log.
- The updater is `crates/mohan-desktop/src/update.rs`. On a Mac it unpacks the new `MOHAN.app`, waits for
  the app to close, swaps the app (keeping the old one until the new one is in place) and opens it again.
  On Windows it runs the downloaded installer silently (`/S /UPDATE`), which waits for the app to close,
  replaces the files and opens MOHAN again.

Environment (all optional): `MOHAN_DATA_DIR` moves the data folder; `MOHAN_UPDATE_URL` points the updater
at another feed (HTTPS, or HTTP on this computer for tests); `MOHAN_API_URL` makes the app use a server
somewhere else instead of starting its own.

## Building the installers

They are built on GitHub (`.github/workflows/installers.yml`), because a Windows installer needs Windows
and a Mac one needs a Mac:

1. Set the new version in `Cargo.toml` (`[workspace.package] version`) and write two or three lines in
   `packaging/whats-new.md` (shown on the release page and in the app's Updates page).
2. Commit, then tag and push: `git tag v0.4.0 && git push origin main v0.4.0`.
3. The workflow builds both installers, **tries each one** (install, start, check the server answers, close
   and check the server stops, self-update from a local feed, refuse a damaged download, and on Windows
   uninstall). On the Mac it also does a **real update**: it installs the last published version, registers
   a patient, lets that copy update itself to the new build, and checks that the patient is still there and
   the database has the new tables. Only then does it publish the release with the installers,
   `latest.json` and `SHA256SUMS.txt`. Installed copies with automatic updates on pick the new version up
   from there.

Running the workflow by hand (Actions › Installers › Run workflow) builds and tries the installers without
publishing; they are attached to the run.

On a Mac you can build and try the Mac installer locally:

```bash
sh scripts/package-mac.sh dist
```

```bash
sh scripts/test-mac-app.sh dist
```

```bash
sh scripts/test-mac-update.sh dist
```

The last one is the real update. It downloads the newest published version that is older than the build in
`dist` (or takes an older `MOHAN-<version>-mac.zip` as a second argument), so run it after raising the version
and before tagging.

| File | What |
| --- | --- |
| `scripts/package-mac.sh` | Builds `MOHAN.app`, the `.dmg` installer and the updater `.zip` (`--universal` for Apple Silicon + Intel) |
| `scripts/test-mac-app.sh` | Tries the packaged Mac app end to end, in its own data folder |
| `scripts/test-mac-update.sh` | Updates the last published version to the packaged one and checks the data came along |
| `packaging/windows/installer.nsi` | The Windows installer (NSIS), including the Updates page |
| `packaging/windows/test-installer.ps1` | Tries the Windows installer end to end |
| `packaging/make-feed.py` | Writes `latest.json` with each installer's size and SHA-256 |
| `packaging/make-icons.mjs` | Draws the app icon and writes the `.icns`, `.ico` and window icon |
| `packaging/whats-new.md`, `packaging/release-notes.md` | Text for the release page |

## What was checked

- Mac, on this machine (Apple Silicon): `scripts/test-mac-app.sh` passes all five parts; the update bar,
  the Updates page and automatic download were walked through in the packaged app.
- A real update on a Mac, with `scripts/test-mac-update.sh`: the published 0.4.0 updated itself to 0.5.0; the
  patient registered in 0.4.0 was kept and the 0.4.0 database took the new migration.
- For 0.6.0 the real update was run by the GitHub workflow on its Mac, not on this machine: the published 0.5.0
  updated itself to 0.6.0, the patient registered in 0.5.0 was kept, the database took migrations 017 to 020,
  and the medicine list was loaded. The first try failed because the test's local feed was slow to answer;
  the test now waits for it.
- The Windows installer and the universal (Apple Silicon + Intel) Mac build are built and tried by the
  GitHub workflow on every release. The Mac runner is Apple Silicon, so the Intel half is built and asked
  for its version there, but not used at length.

## Not done yet

- Code signing and Apple notarisation (needs paid certificates); until then the first-open warnings above.
- Linux packages.
- A real update on Windows (an older installed version to the new one). The Mac has that check; on Windows
  the installer is tried updating itself to the same build.
- The installed app is a single-computer set-up. Several computers sharing one hospital database still
  means running `mohan-api` with a real PostgreSQL (`DATABASE_URL`) as described in the README.
