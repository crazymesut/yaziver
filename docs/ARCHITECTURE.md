# Architecture

YaziVer is one Rust binary (`yaziver`) plus a dependency-free JavaScript client
(`assets/yaziver.js`). There is no installer service, no Electron, no Node runtime: the binary
embeds its web pages, translations and the client script.

```
 browser tab                         yaziver (user's computer)                      printers
 ───────────                         ─────────────────────────                      ────────
 yaziver.js ──ws://127.0.0.1:8182──▶ server.rs  ─▶ security.rs ─▶ protocol.rs ─▶ printing/
            ──wss://localhost:8181─▶  (axum)      origin + sig     calls,         ├ cups.rs     lp / lpstat
                                                                     limits        ├ win.rs      spooler / SumatraPDF
 site's server ◀── signer(message, request) ── yaziver.js                          └ network.rs  raw TCP :9100
 (private key)

 tray menu (tray.rs) ─▶ management page (ui.rs, random port, token) ─▶ config.toml (atomic writes)
```

## Modules

| File | Responsibility |
|---|---|
| `main.rs` | Command line (`clap`): `app`, `run`, `ui`, `setup`, `add-site`, `keygen`, `printers`, `trust-ca`, `status` |
| `config.rs` | `config.toml` model, validation, warnings for risky settings, atomic writes, origin normalization |
| `server.rs` | HTTP/WebSocket servers (`ws://` and `wss://`), Host check, connection and job limits, config reload, graceful shutdown |
| `security.rs` | Origin allowlist with `*` patterns, Ed25519 signature check, timestamp window, replay cache |
| `protocol.rs` | Message format, call dispatch, per-site printer lock and alias resolution |
| `printing/mod.rs` | Job validation and decoding, target resolution (system / network / alias / `tcp://`), time-limited command runner |
| `printing/cups.rs` | macOS and Linux: `lpstat`, `lp` |
| `printing/win.rs` | Windows: winspool raw jobs, SumatraPDF for PDF |
| `printing/network.rs` | Raw TCP with connect and write time limits, partial-send reporting |
| `certs.rs` | Local CA (name-constrained) and localhost certificate, renewal, trust-store integration |
| `ui.rs` | Management page and its token-protected JSON API |
| `sites.rs`, `printers_cfg.rs`, `invite.rs` | Site, network printer, alias and "add site" link operations used by the UI |
| `history.rs` | Print history (metadata only) as JSON lines |
| `tray.rs`, `autostart.rs` | Tray icon and menu (macOS, Windows), start at login |
| `instance.rs` | A second tray copy opens the management page of the running one and ends |
| `i18n.rs` | UI and tray translations from `assets/lang/*.json` (embedded by `build.rs`) |
| `update.rs` | Daily "is there a newer release?" check (optional) and the in-app update: download, SHA-256 check, version check, replace, restart |
| `fuzz.rs` | Test-only randomized robustness tests (not compiled into the binary) |

## A print request, step by step

1. The page calls `pb.printRaw('label', zpl)`. The client connects if needed (trying
   `wss://localhost:8181`, then `ws://localhost:8182`, then `ws://127.0.0.1:8182`) and waits
   for the `hello` event, which says whether the site must sign.
2. For a signed site, the client builds the params JSON once, asks `signer(message, request)`
   for a signature (the site's server holds the key), and sends exactly those bytes.
3. `server.rs` has already checked `Host` and `Origin` during the upgrade. It takes a
   per-connection slot (4) and a global job slot (32), then hands the text to `protocol.rs`.
4. `protocol.rs` parses the request, checks the call name, asks `security.rs` to verify the
   signature (time window, `verify_strict`, replay cache), checks the site's printer lock after
   resolving aliases, then runs the job on a blocking thread.
5. `printing/` decodes the data, resolves the target and either runs `lp` / the spooler /
   SumatraPDF with a time limit, or writes to the network printer.
6. The answer goes back as `{ id, ok, result: { printer, bytes, copies, jobId?, status } }`
   and the job is added to the history.

## Concurrency

- One tokio runtime. Each WebSocket connection has a reader loop and a writer task joined
  by a bounded channel. Print jobs run in `spawn_blocking`.
- `MAX_CONNECTIONS = 128`, `MAX_IN_FLIGHT = 4` per connection, `MAX_JOBS = 32` in total.
- Shutdown (tray **Quit**, Ctrl+C, SIGTERM) stops accepting work, then acquires every job slot
  (waits up to 15 s), so running jobs finish before the process exits.
- `config.toml` is re-read when its contents change (checked every 0.5 s); sites whose rules changed have their open
  connections closed so that the next connection gets the new rules.

## Configuration and files

Next to `config.toml`: `certs/` (CA and localhost certificate and keys) and `history.jsonl`.
Config changes (and history trimming) go to a temporary file in the same folder, are flushed,
then renamed over the old file, so a crash leaves either the old or the new file. History
entries are appended one line at a time; a damaged line is skipped when reading. A
certificate renewal deletes the certificate's metadata file first and writes it last, so an
interrupted renewal is detected and redone on the next start.

## Platform differences

| | macOS | Windows | Linux |
|---|---|---|---|
| UI | menu bar | notification area | none; `yaziver ui` prints the page URL |
| System printers | CUPS (`lpstat`, `lp`) | winspool API | CUPS (`lpstat`, `lp`) |
| PDF | CUPS | SumatraPDF (`pdf.sumatra_path`, next to the exe, or in `Program Files` / `%LOCALAPPDATA%`) | CUPS |
| Trust store | login keychain | current user root store | NSS databases (Chrome, Firefox) via `certutil` |
| Start at login | LaunchAgent | `Run` registry key | not built in; use your desktop's autostart or a systemd user unit |

## Tests

| Kind | Where | Runs |
|---|---|---|
| Unit | `#[cfg(test)]` in each module | `cargo test` |
| Randomized (fuzz-style) | `src/fuzz.rs` | `cargo test`; longer: `YAZIVER_FUZZ_ITERS=300000 cargo test --release fuzz` |
| Integration | `tests/websocket.rs`, `tests/cli_and_printing.rs` | `cargo test`; start the real binary on free ports with a fake TCP printer and, on Unix, fake `lp`/`lpstat` |
| JavaScript client | `tests/js/*.test.mjs` | `npm test` |
| Type definitions | `tests/js/types.ts` | `npm run typecheck` |
| Real hardware | [HARDWARE_TESTING.md](HARDWARE_TESTING.md) | by hand, before a release |

`cargo-fuzz` is not used: it needs a nightly compiler and a library target, and this crate is
a single binary. `src/fuzz.rs` runs the same idea (random and mutated inputs against every
parser that sees untrusted data, plus a differential test of the origin matcher) on stable.

## Releases

`.github/workflows/build.yml` runs on a `v*` tag: tests, release builds for macOS (universal
`.app`, ad-hoc signed), Windows x64 (static CRT; `yaziver.exe` without a console window and
`yaziver-cli.exe` with one; as a zip and as `YaziVer-setup.exe`) and Linux x64 (built on
Ubuntu 22.04 for an older glibc), then a GitHub Release with `SHA256SUMS.txt` and a build
provenance attestation.

In-app updates (`update.rs`) depend on the release format. Installed copies download
`SHA256SUMS.txt`, its signature `SHA256SUMS.txt.sig` (base64 Ed25519 over the file's bytes,
made by the release job with the `UPDATE_SIGNING_KEY` secret of the `release` environment)
and `YaziVer-macos.zip` / `YaziVer-windows-x64.zip` /
`YaziVer-linux-x64.tar.gz` from `releases/download/vX.Y.Z/`, and expect `YaziVer.app`,
`YaziVer/yaziver-cli.exe` or `YaziVer/yaziver` inside, with `--version` printing exactly
`yaziver X.Y.Z`. Renaming a package or changing its layout breaks updating from older
versions: keep them, or keep the old names alongside.

The Windows packages include SumatraPDF. Its version and SHA-256 are pinned in `build.yml`;
a new SumatraPDF reaches users only with a YaziVer release.

`YaziVer-setup.exe` (`installer/yaziver.iss`, Inno Setup) installs the files of the zip for the
current user in `%LOCALAPPDATA%\Programs\YaziVer`. In-app updates replace those files from the
zip, as in an unzipped folder, so the install folder must stay writable without admin rights.
The uninstaller removes only the files the installer knows: when a release adds a file to the
zip, copies updated in-app keep that file after uninstalling unless it is listed in
`[UninstallDelete]`.

The Homebrew cask in `Casks/yaziver.rb` pins the macOS zip's SHA-256; update `version` and
`sha256` together after each release (the value is in the release's `SHA256SUMS.txt`).
