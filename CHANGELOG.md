# Changelog

All notable changes. Versions follow [Semantic Versioning](https://semver.org/); the
WebSocket protocol and the JavaScript API stay backward compatible within 0.x minor releases
unless a change is listed under **Changed (compatibility)**.

## Unreleased

## 0.5.0 — 2026-12-31

Upgrading from 0.4.0: use the management page's **Updates** tab, or
`brew upgrade --cask yaziver`. On Windows you can also run the new `YaziVer-setup.exe`.

### Security

- In-app updates check that `SHA256SUMS.txt` is signed with the YaziVer release key
  (Ed25519; the public key is built into the app) before downloading the package. Unsigned or
  wrongly signed releases are refused with the new error code `update_signature`. The key is
  a secret of a GitHub environment that needs the maintainer's approval for each release.
  Versions up to 0.4.0 do not check the signature.

### Added

- Windows installer, `YaziVer-setup.exe`. It installs for the current user without admin
  rights, adds a Start menu shortcut and an uninstaller, and takes over from an unzipped copy
  (sites, certificates and start at login are kept). In-app updates work as before.
- The Windows packages include SumatraPDF 3.6.1, so PDF printing works without downloading
  anything else. Updating in the app adds it too, and replaces a `SumatraPDF.exe` you put next
  to `yaziver.exe`. `pdf.sumatra_path` still takes precedence.
- Demo videos (English and Turkish) in `README.md` and `README.tr.md`.

### Changed

- Opening YaziVer while it already runs (macOS, Windows) shows its management page. Before, a
  second tray icon appeared that said "Not running".
- Dependencies updated: ed25519-dalek 3, rcgen 0.14, axum-server 0.9, tokio 1.55 and
  toml_edit 0.25.22. ed25519-dalek 3 brings curve25519-dalek 5.1, which fixes
  RUSTSEC-2026-0620, so `cargo audit` no longer ignores it. The local CA stays the same;
  browsers do not need to trust it again.

### Fixed

- The tray app ends on Ctrl+C and SIGTERM. Before, the service stopped but the app stayed
  open with its icon saying "Running".

## 0.4.0 — 2026-12-18

Upgrading from 0.3.0: download the new package from the release page, or run
`brew upgrade --cask yaziver`. 0.3.0 cannot update itself; from 0.4.0 on, the management
page's **Updates** tab can.

### Security

- Signed requests: a signature is remembered by its decoded bytes, so sending the same
  signature with whitespace or padding changes is detected as a replay.
- Signed requests: extreme timestamp values no longer overflow the time check (a debug build
  panicked; in a release build the subtraction wrapped around).
- The replay cache is bounded (100,000 signatures); when it is full new signed requests get
  `busy` instead of memory growing without limit.
- Origin patterns with several `*` are matched in linear time; a crafted origin could make
  the old matcher take exponential time.
- `wss://` (HTTP/2): the DNS-rebinding check and the "add site" request read the host from
  `:authority` when there is no `Host` header. Before, every HTTP request to the `wss://`
  port was refused, including the `/add` page served there.
- Management page token comparison is constant-time.
- Limits: 128 open connections, 4 requests in progress per connection, 32 in total.
- The Laravel example checks the user (`Gate`), the call, the printer and the time, and
  computes the hash itself from the params instead of signing any hash the browser sends.

### Fixed

- A site locked to an alias (`printer = "label"`) could not print at all and saw an empty
  printer list, because the lock was compared with the printer the alias stands for. It now
  prints through the alias (or that printer), and its list shows only the alias.

### Reliability

- CUPS and SumatraPDF commands have time limits (30 s queries, 2 min submit, 5 min
  SumatraPDF) and are stopped when they hang; new error code `print_timeout`.
- Network printers: connection failures say nothing was sent; failures during sending say
  how many copies were fully sent. The shutdown of the connection is also time-limited.
- Quitting (tray, Ctrl+C, SIGTERM) waits up to 15 s for running jobs.
- When CUPS is not available, the printer list still shows network printers (with a log
  warning) instead of failing.
- When a site is removed or changed, its open connections are closed (`4003` / `1012`) so the
  new rules apply immediately.
- The config file, and the history file when it is trimmed, are written atomically
  (temporary file + rename); an interrupted certificate renewal is repaired on the next start.
- Risky but valid settings (non-loopback listen address, unsigned non-local site, duplicate
  names, `allow_direct_network`) are logged as warnings.

### Added

- Management page: the installed version next to the title, and an **Updates** tab with the
  latest version, the last check time, a switch for the daily automatic check
  (`check_updates`), **Check now**, and **Update**: download from the GitHub release, check
  its SHA-256 and version, replace the app (macOS `.app`, Windows folder, Linux x64 binary),
  finish running jobs, restart. Not offered for Homebrew installs (`brew upgrade`) or copies
  that are not an installed release. In `yaziver ui` mode the daily check now also runs on
  Linux and prints a line when a newer version exists.
- Tray menu (macOS, Windows): an **Updates (vX.Y.Z)** submenu with **Check now** (opens the
  **Updates** tab when a newer version exists) and **Check automatically**, the same setting
  as on the page.
- Print results include `status`: `queued` (accepted by the system queue) or `sent`
  (delivered to a network printer).
- JavaScript client: `off()`; errors have `outcomeUnknown` (a print whose answer was lost may
  have printed: do not retry blindly); the signer gets a second argument
  `{ call, id, timestamp, params }`; a request is not sent if the connection closed while the
  signer was waiting; a failed `send` no longer leaves a pending request; new error code
  `signer_failed`. TypeScript definitions for all of these, plus `info` and `YaziVer.Error`.
- Tests: integration tests that run the real service with a fake network printer and fake
  CUPS tools, randomized robustness tests, JavaScript client tests, a TypeScript type check.
- CI on every push and pull request (Linux, macOS, Windows), `cargo audit`, Dependabot.
  Release workflow actions are pinned to commit SHAs and releases get a build provenance
  attestation.
- `SECURITY.md`, `CONTRIBUTING.md`, `docs/ARCHITECTURE.md`, `docs/SECURITY_MODEL.md`,
  `docs/HARDWARE_TESTING.md`.

### Changed (compatibility)

- `max_clock_skew_secs` above 86400 (one day) and `tls.listen` on the same port as `listen`
  are now rejected at start with a message. Both were already broken or unsafe settings.
- A `call` name that is not 1–64 characters of `a-z 0-9 . _` is answered with `bad_request`
  instead of `unknown_call`.
- The Laravel signing endpoint now expects `{ call, id, timestamp, params }` instead of
  `{ message }`. Update the page's `signer` together with the controller (see README).
- The Homebrew cask checks the download's SHA-256.

### Dependencies

- `toml` 1.2, `toml_edit` 0.25, `tray-icon` 0.26, `dirs` 7. Existing config files are read
  and written the same way.
- GitHub Actions: `checkout` 7, `setup-node` 7, `upload-artifact` 7,
  `attest-build-provenance` 4.

## 0.3.0 — 2026-12-16

- Add a site from a shared link (the user still approves it on the management page).
- Translations moved to `assets/lang/*.json`.
- App icon in page headers.

## 0.2.1 — 2026-12-16

- Printer aliases, network printer management, print history, update check.
- HTML, JavaScript, Vue, React and Angular examples.

## 0.1.0

- First release: WebSocket bridge, Ed25519-signed sites, CUPS / Windows spooler /
  SumatraPDF / raw TCP printing, local certificates, tray app, management page.
