# Security model

What YaziVer protects, against whom, how, and where the protection ends.

## What is being protected

YaziVer turns "a web page" into "paper coming out of a printer on this computer". The
assets are:

1. **The printers**: no page may print unless the user allowed its site, and only to the
   printers that site was given.
2. **The site's identity**: a site with a key cannot be impersonated by another page, even one
   served from the same computer or a look-alike domain.
3. **The computer**: nothing a page sends may run commands, read or write files, or reach
   other machines on the network.
4. **The settings**: only the user, on the management page, can add or change sites,
   printers and aliases.

## Attackers considered

| Attacker | Can do | Must not be able to |
|---|---|---|
| Any web page the user visits | Run JavaScript, open WebSockets and send HTTP requests to `localhost` | Connect, print, read the printer list, change settings |
| A page on a site the user added | Everything the site was allowed | Print to other printers, use other sites' rules, bypass the signature |
| A page on the same domain as an added site (e.g. an XSS or a user-uploaded HTML page) | Connect as that origin | Print on a **signed** site without the server's signature |
| Someone on the local network | Reach open ports of the computer | Reach YaziVer (it listens on `127.0.0.1` by default) |
| DNS rebinding (`evil.example` resolving to `127.0.0.1`) | Send requests that reach the local port | Get an answer: the `Host` header / HTTP/2 `:authority` must be a localhost name |

Not considered: malware running as the same user (it can edit `config.toml`), physical access,
and a compromised website server (it holds the private key, so it *is* the site).

## The checks, in order

### 1. Who may connect

- The service listens on `127.0.0.1:8182` (`ws://`) and `127.0.0.1:8181` (`wss://`). Other
  addresses are possible but produce a warning in the log.
- Every HTTP request, including the WebSocket upgrade, must name a localhost host
  (`localhost`, `127.0.0.1`, `[::1]`) in `Host` or, for HTTP/2, in `:authority`. Otherwise
  `403`. This stops DNS rebinding.
- The WebSocket's `Origin` must match a configured site. Otherwise the socket is closed with
  `4003` right after the upgrade, before any request is read. Browsers always send `Origin`
  and pages cannot change it, so this is the per-site permission. (Non-browser programs can
  send any `Origin`; they are local programs and out of scope, see above.)
- Origin patterns: `*` matches one or more of `A-Z a-z 0-9 -` in one place (scheme,
  one subdomain label, or port). It never matches `.` or `:`, so `https://*.shop.example`
  cannot match `https://shop.example.attacker.com`. Matching time is linear in the input.

### 2. Whether the request really comes from the site's server

For a site with `require_signature = true`, every request carries `timestamp` and
`signature`. YaziVer rebuilds

```
<call>\n<id>\n<timestamp>\n<sha256 hex of the params JSON, as received>
```

and verifies the Ed25519 signature with the site's public key (`verify_strict`: no
non-canonical or small-order encodings).

- **Freshness**: the timestamp must be within `max_clock_skew_secs` (default 300, at most
  86400) of the computer's clock. The arithmetic cannot overflow on hostile values.
- **Replay**: each valid signature is remembered (by its 64 decoded bytes, so another base64
  spelling of the same signature is still a replay) until its timestamp leaves the window.
  The memory is bounded at 100,000 signatures; when full, new signed requests get `busy`
  instead of growing memory.
- **Key change**: editing or removing a site takes effect on the next request; open
  connections of that site are closed (`4003` removed, `1012` changed).

What a signature does **not** prove: that the request is a good idea. The site's server
decides what to sign. The Laravel example checks the user, the call, the printer and the time
and computes the hash itself from the params; an endpoint that signs any message a browser
sends ("hash-only signing") turns every logged-in user, and any script injected into the page,
into an unlimited signer. See README → *Connecting your website*.

Unsigned sites (`require_signature = false`) rely on the origin check alone. That is fine for
`localhost` development and trusted internal networks, and unsafe on the internet: any XSS on
the site can print. A warning is logged for unsigned sites that are not loopback.

### 3. What the site may do

- Calls are limited to `agent.info`, `printers.list`, `printers.default`, `print.raw`,
  `print.pdf`; anything else is `unknown_call` (malformed names are `bad_request`).
- A site locked to a printer (`printer = "label"`) may print only to it. Names are compared
  after aliases are resolved: a site locked to the alias `label` reaches only the printer
  `label` stands for (by either name), never another printer; `printers.list` shows it only
  the alias. Names must match exactly (`LABEL` or `label ` are refused).
- Network printers: only those in `[[network_printers]]`. A `tcp://host:port` address works
  only with `allow_direct_network = true` (off by default, warned about), because it would
  let a site make the computer open TCP connections to any machine it can reach (SSRF).
- Inputs are validated before anything is sent: copies 1–999, job names cleaned and limited
  to 120 characters, data decoded (`plain` / `base64` / `hex`), PDFs must start with `%PDF-`,
  charsets must be known, PDF options are `key=value` with a restricted character set.

### 4. How printing happens

- `lp`, `lpstat` and SumatraPDF are started with an argument list, never a shell. Printer
  names, job names and options cannot inject arguments: each PDF option is passed as the
  value of `-o` (CUPS) or inside the single `-print-settings` argument (SumatraPDF); keys
  are limited to `A-Z a-z 0-9 - _ .` and values may not contain whitespace, control
  characters or commas. Raw data is passed on stdin (`lp`); PDFs go through a private
  temporary file (`tempfile`, removed afterwards).
- The SumatraPDF in the Windows packages is an unmodified official release. The build downloads
  it over HTTPS and stops if its SHA-256 is not the pinned one. PDFs from allowed sites are
  parsed by it, so its security fixes need a YaziVer release.
- Each command has a time limit (30 s queries, 2 min submit, 5 min SumatraPDF) and is killed
  when it is exceeded, so a hung CUPS cannot pile up blocked threads.
- Raw TCP has connect and write time limits; the error says whether nothing or how many
  copies were sent.

### 5. Resource limits

| Limit | Value |
|---|---|
| Message size | `max_message_mb` (default 64 MB) |
| Open WebSocket connections | 128 (more are refused with `503`) |
| Requests in progress per connection | 4 |
| Requests in progress in total | 32 |
| Replay cache | 100,000 signatures |
| Shutdown wait for running jobs | 15 s |

### 6. Management page

- Runs on a separate random port on `127.0.0.1`, opened from the tray menu or by starting
  YaziVer again (or printed by `yaziver ui`).
- Starting it again sends `POST /open` to the service port, which only makes the running copy
  open its page; the answer contains neither the address nor the token. It needs a custom
  header with a hash of the config file's path, so websites cannot send it (CORS preflight,
  as below) and copies of other users or with another config do not react.
- Every API call needs the `X-YaziVer-Token` header with a random token that changes on each
  launch (compared in constant time). A custom header cannot be sent cross-origin without a
  CORS preflight, which the page does not answer, so other sites cannot call it (no CSRF).
- The `Host` must be exactly the page's own address.
- The page renders data with `textContent` / `new Option(...)`, never as HTML.

### 7. "Add site" links

A link (`/add#site=…&key=…`) carries only an origin and a **public** key. The `/add` page
submits it to `/add/request`, which accepts the request only from the service's own page
(`Origin` equal to the addressed host). The request then waits, for at most 5 minutes, until
the user approves it on the token-protected management page. A link cannot add a site by
itself, cannot carry a private key and cannot change an existing site.

### 8. TLS

- A local CA is created on first run. Its private key is stored with owner-only permissions
  (`0600` on Unix) and it is **name-constrained** to `localhost`, `127.0.0.1` and `::1`, so
  even if it leaked it could not be used to impersonate other sites.
- The leaf certificate is valid 820 days and renewed 60 days before expiry; an interrupted
  renewal is repaired on the next start.
- `yaziver setup --skip-trust` creates certificates without touching the trust store.

### 9. Updates and supply chain

- The automatic update check only asks the GitHub API for the latest release tag (through
  the system's `curl`, HTTPS only, also after redirects). Nothing is downloaded or installed
  automatically. It can be disabled with `check_updates = false` or on the **Updates** tab.
  The tag is accepted only as `MAJOR.MINOR.PATCH`, because it becomes part of the download
  URL.
- Installing an update needs a click on the management page (token-protected, like the rest
  of its API). YaziVer downloads the package, `SHA256SUMS.txt` and `SHA256SUMS.txt.sig`
  from the same GitHub release, verifies the Ed25519 signature of `SHA256SUMS.txt` with the
  release public key built into the app (`UPDATE_KEY` in `update.rs`), checks the SHA-256,
  unpacks into a staging folder next to the install, runs the
  new program's `--version` and requires exactly the expected version, then swaps it in by
  renaming (rolled back if a step fails). The new program runs with the same user's rights;
  no privilege elevation is attempted.
- The private signing key is a secret of the `release` environment on GitHub. Only the
  release job of `build.yml` can read it, only for `v*` tags, and only after the maintainer
  approves that run. The job also checks that the secret matches the public key in the app.
- What this protects against: corrupted or truncated downloads, a wrong or mixed-up package,
  a package for another version, a half-installed update, and release files that were
  replaced or added on GitHub without going through an approved release run (for example
  with a leaked token that can upload release assets or push tags). What it does **not**
  protect against: a compromised maintainer account (it can approve a run), changes to the
  workflow or code that the maintainer approves without noticing, or a compromised build
  environment. Versions up to 0.4.0 check only the SHA-256 from the same release. The
  packages are not code-signed with a paid certificate, so the operating system shows no
  publisher. Users who need more should verify the build provenance attestation
  (`gh attestation verify`) and update by hand, or turn the check off.
- If the signing key is lost or must be replaced, the next release has to be signed with the
  old key while carrying the new public key; without the old key, installed copies cannot
  update themselves and need one manual update.
- Homebrew installs are not replaced by the app; `brew upgrade` stays in charge of them.
- Releases are built by GitHub Actions from a tag, with `SHA256SUMS.txt` and a signed build
  provenance attestation (`gh attestation verify`). Actions are pinned to commit SHAs.
- Binaries are not code-signed with a paid certificate (macOS ad-hoc signature only).
  Users must trust the GitHub release page; checksums and attestations help verify it.
- `cargo audit` runs in CI. Ignored advisories are listed with reasons in
  `.cargo/audit.toml`.

## Known limits and residual risks

- **Printers themselves are unauthenticated.** Anyone on the LAN can send a job to a
  port-9100 printer directly; YaziVer does not make that worse, but cannot prevent it.
- **"Sent" is not "printed".** Neither CUPS/spooler acceptance (`queued`) nor raw TCP
  delivery (`sent`) means paper came out. A retry after a lost answer can print twice; the
  client marks such errors with `outcomeUnknown`.
- **Unsigned sites trust the whole origin**, including any XSS on it.
- **Hash-only signing endpoints** sign whatever they are given.
- **Local programs** can connect with any `Origin` header. They could also print directly,
  so this is outside the browser threat model.
- **The private key of a site** lives on that site's server; if it leaks, remove the site (or
  create a new key) on every computer. There is no central revocation.
