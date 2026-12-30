<p align="center">
  <img src="assets/icons/icon.png" alt="YaziVer" width="128">
</p>

<h1 align="center">YaziVer</h1>

<p align="center"><b>English</b> | <a href="README.tr.md">Türkçe</a></p>

YaziVer lets your website print silently, without a print dialog, on the printers of the computer the user is sitting at. It is a small app written in Rust that runs on that computer. Your web page talks to it over a local WebSocket.

<p align="center">
  <a href="https://youtu.be/R18PGWYk84I"><img src="docs/images/video-en.jpg" alt="Video: print a shipping label from your website with YaziVer" width="640"></a>
</p>

<p align="center"><a href="https://youtu.be/R18PGWYk84I">Watch the one-minute demo</a> | <a href="https://youtu.be/GD10AhyJB8c">Türkçe</a></p>

```
Your web page  ──WebSocket──▶  YaziVer (user's computer)  ──▶  USB / system / network printer
      │
      └──signature request──▶  Your server (holds the private key)
```

- Raw commands for label and receipt printers: ZPL, EPL, ESC/POS, PCL
- PDF printing: CUPS on macOS/Linux, SumatraPDF (included) on Windows
- Network printers over raw TCP (port 9100)
- Per-site permission, Ed25519-signed requests, optional per-site printer lock
- Printer aliases: a site prints to `label`, each computer decides which printer that is
- Print history: what was printed, from which site, and why a job failed
- Management page in 5 languages: English, Türkçe, Deutsch, Français, Español
- Dependency-free JavaScript client and a Laravel example

## Contents

- [Platform support](#platform-support)
- [Installation](#installation)
- [Quick test](#quick-test)
- [Managing sites](#managing-sites)
- [Connecting your website (Laravel)](#connecting-your-website-laravel)
- [JavaScript API](#javascript-api)
- [WebSocket protocol](#websocket-protocol)
- [Error codes](#error-codes)
- [Command line](#command-line)
- [Configuration](#configuration)
- [HTTPS / wss and certificates](#https--wss-and-certificates)
- [Security](#security)
- [Troubleshooting](#troubleshooting)
- [Uninstalling](#uninstalling)
- [Development](#development)

## Platform support

| Platform | Interface | System printing | Status |
|---|---|---|---|
| macOS | Menu bar app | CUPS (`lp`, `lpstat`) | Supported |
| Windows | System tray app | Windows spooler; SumatraPDF (included) for PDF | Supported |
| Linux | No tray icon; `yaziver ui` | CUPS (`lp`, `lpstat`) | Command line + management page |

## Installation

### Download

| Platform | File |
|---|---|
| macOS (Apple Silicon and Intel) | [YaziVer-macos.zip](https://github.com/crazymesut/yaziver/releases/latest/download/YaziVer-macos.zip) |
| Windows x64 | [YaziVer-setup.exe](https://github.com/crazymesut/yaziver/releases/latest/download/YaziVer-setup.exe) (installer) |
| Windows x64, without installing | [YaziVer-windows-x64.zip](https://github.com/crazymesut/yaziver/releases/latest/download/YaziVer-windows-x64.zip) |
| Linux x64 | [YaziVer-linux-x64.tar.gz](https://github.com/crazymesut/yaziver/releases/latest/download/YaziVer-linux-x64.tar.gz) |

All versions and checksums are on the [releases page](https://github.com/crazymesut/yaziver/releases).

### macOS

With Homebrew:

```bash
brew tap crazymesut/yaziver https://github.com/crazymesut/yaziver
brew trust --cask crazymesut/yaziver/yaziver   # Homebrew 7+
brew install --cask yaziver
```

Or manually:

1. Move `YaziVer.app` to `/Applications`. (No `.app`? See [Building the macOS app](#building-the-macos-app).)
2. Run this once in Terminal:

   ```bash
   xattr -dr com.apple.quarantine /Applications/YaziVer.app
   ```

3. Open `YaziVer.app`. On first launch YaziVer:
   - creates its config file and a local certificate,
   - asks for permission to trust that certificate,
   - enables **Start at login** (you can turn this off from the menu).
4. A printer icon appears in the menu bar.

Move the app to its final location *before* the first launch: start at login records the path of the executable. If you move it later, toggle **Start at login** off and on.

### Windows

1. Download and open `YaziVer-setup.exe`. If Windows shows a blue window, click **More info → Run anyway**.
2. Click **Install**, then **Finish**. On first launch, Windows asks whether to trust YaziVer's local certificate: click **Yes**.
3. A printer icon appears in the system tray. YaziVer starts by itself when you log in (you can turn this off from the menu).

Nothing else is needed: [SumatraPDF](https://www.sumatrapdfreader.org/), which prints the PDFs, is included. To use another copy, set `[pdf] sumatra_path` in the config.

YaziVer is installed for your user only, in `%LOCALAPPDATA%\Programs\YaziVer`, without admin rights. For the [command line](#command-line), use `yaziver-cli.exe` in that folder.

**Without installing:** extract the zip into a permanent folder and double-click `yaziver.exe`.

**Moving from the zip to the installer:** run the installer. It closes the running YaziVer, so do not print meanwhile. Your sites and certificates are kept, and start at login switches to the installed copy. You can then delete the old folder. If you keep a `config.toml` next to `yaziver.exe`, copy it to `%APPDATA%\yaziver\` first, together with the `certs` folder.

### Linux

CUPS must be installed. For automatic certificate trust in Chrome and Firefox, install `certutil` as well (Debian/Ubuntu: `sudo apt install libnss3-tools`).

```bash
yaziver setup   # once: config, certificates, certificate trust
yaziver ui      # starts the service and prints the management page URL
```

## Quick test

With YaziVer running, open **http://localhost:8182/demo**. The demo page connects, lists your printers and lets you send test jobs. It works out of the box because the default config allows pages served from `localhost`.

## Managing sites

Click the printer icon in the menu bar or tray and choose **My sites...**, or open YaziVer again while it runs. A page opens in your browser. Pick your language at the top. (On Linux, open the URL printed by `yaziver ui`.)

### 1. Create a site (first computer, once per site)

Click **Create**, enter the address (`mesutkurt.net`) and choose a printer. You get two keys:

- **Private key**: goes to your website's server. It is shown only once.
- **Public key**: for your other computers.

### 2. Add the site on other computers

Click **Add**, enter the same address, paste the public key and choose a printer. A private key is accepted too; only the public key derived from it is stored.

### 3. Choose what the site may print to

- **A specific printer**: the site sees only that printer and can print only to it.
- **All printers**: the site can list the printers on this computer and choose one. It does not mean "print on all of them".

### 4. Edit, delete, test

Use **Edit** and **Delete** on a site, and **Test** to print a test page. Changes apply immediately, no restart. Open connections of a site whose rules changed are closed.

### 5. Printer aliases

The same printer is rarely called the same thing on two computers. On the **Printers** tab, click **Add alias**, enter a name such as `label` and choose the printer it stands for on this computer. Your website then prints to `label` everywhere:

```js
await pb.printRaw('label', zpl);
```

A site sees the alias name, not the printer behind it. A site that is locked to a printer can use only the aliases of that printer.

### 6. Network printers

On the **Printers** tab, click **Add printer**, enter a name and the IP address (port 9100 if omitted). **Test connection** checks the address without printing anything. No restart is needed.

### 7. Print history

The **History** tab lists recent jobs: time, site, printer, and the error if a job failed. It is stored in `history.jsonl` next to the config file and contains no printed content.

### 8. Updates

The installed version is shown next to the title on every tab. The **Updates** tab shows it again with the latest released version and when it was last checked.

- **Check for updates automatically** (on by default, the `check_updates` setting): once a day YaziVer asks GitHub which version is the latest. Only the version number is fetched; nothing is downloaded or installed. The tray menu then shows **New version available**.
- **Check now** asks right away.
- The tray menu (macOS, Windows) has an **Updates (vX.Y.Z)** submenu with the installed version in its title, **Check now** and **Check automatically** (the same setting). When a newer version is found, **Check now** opens the **Updates** tab and the submenu shows the new version.
- **Update to vX.Y.Z** appears when a newer version exists. YaziVer downloads the release package and `SHA256SUMS.txt` from the GitHub release, checks that `SHA256SUMS.txt` is signed with the YaziVer release key (Ed25519, the public key is built into the app), checks the package's SHA-256, unpacks it, checks that the new program runs and reports the expected version, then replaces itself. Running print jobs are finished first (up to 15 s), then YaziVer restarts and opens the **Updates** tab again. If any step fails, nothing is changed. The previous version is kept next to the new one until the next start, then deleted.

What is replaced: the app bundle on macOS (`YaziVer.app`), the program files in the YaziVer folder on Windows (`config.toml` and other files you added stay), the `yaziver` binary on Linux x64. Sites, certificates and history are in the config folder and are not touched.

The **Update** button is not offered, and the release page is linked instead, when:

- YaziVer was installed with Homebrew: run `brew upgrade --cask yaziver`.
- The program is not an installed release (for example a `cargo build` binary), or there is no package for the system (Linux on ARM).
- The config file is inside the app bundle.
- YaziVer cannot write to its own folder (for example `/usr/local/bin` without admin rights): update it by hand.

On Linux, the new version keeps running in the same terminal and prints a new management page address. If you run YaziVer under systemd or another supervisor, update by replacing the binary and restarting the service instead: the supervisor would stop the restarted process.

The signing key is kept on GitHub as a secret that only the release workflow can use, after the maintainer approves the release. So files that were changed or uploaded on the release page by other means are refused. It does not protect against a compromised maintainer account or build (see [docs/SECURITY_MODEL.md](docs/SECURITY_MODEL.md)). Versions up to 0.4.0 do not check the signature yet. To check a release yourself (including its build provenance), see [CI](#ci).

## Connecting your website (Laravel)

1. Copy `assets/yaziver.js` to `public/js/`.
2. Copy `examples/laravel/YaziVerController.php` to `app/Http/Controllers/`.
3. Add the private key to `.env`:
   ```
   YAZIVER_SECRET_KEY=your-private-key
   ```
4. Add to `config/services.php`:
   ```php
   'yaziver' => ['secret_key' => env('YAZIVER_SECRET_KEY')],
   ```
5. Decide who may print, e.g. in `AppServiceProvider::boot()`:
   ```php
   Gate::define('yaziver-print', fn ($user) => $user->can_print);
   ```
6. Add to `routes/web.php`:
   ```php
   use App\Http\Controllers\YaziVerController;

   Route::post('/yaziver/sign', [YaziVerController::class, 'sign'])
       ->middleware(['auth', 'throttle:240,1']);
   ```
7. On your page:
   ```html
   <select id="printer"></select>
   <button id="print">Print</button>

   <script src="/js/yaziver.js"></script>
   <script>
   const pb = new YaziVer({
     signer: async (message, request) => {
       const r = await fetch('/yaziver/sign', {
         method: 'POST',
         headers: {
           'Content-Type': 'application/json',
           'Accept': 'application/json',
           'X-CSRF-TOKEN': document.querySelector('meta[name=csrf-token]').content,
         },
         body: JSON.stringify(request),
       });
       if (!r.ok) throw new Error('Could not get a signature');
       return (await r.json()).signature;
     },
   });

   const select = document.getElementById('printer');
   pb.listPrinters().then(list => {
     for (const p of list) select.add(new Option(p.name, p.name, p.isDefault, p.isDefault));
   });

   document.getElementById('print').onclick = () =>
     pb.printPdfUrl(select.value, '/invoices/42/pdf').catch(e => alert(e.message));
   </script>
   ```

Only PHP's built-in `sodium` extension is needed.

The browser sends the whole request (`call`, `id`, `timestamp` and the exact `params` JSON) to your server. The controller checks the user (`Gate`), the call, the printer (`PRINTERS`) and the time, then builds and signs the message itself. Anyone who can get a signature can print as your site, so keep the endpoint behind `auth`, `throttle` and your own checks.

> [!NOTE]
> Older versions of this example signed whatever `message` the browser sent. That message holds only a SHA-256 hash of the params, so the server could not see what it was signing. If you still use such an endpoint, it only proves that a logged-in user asked, not what is printed or where. Large PDFs now pass through your server once more; raise `post_max_size` if needed.

Not using Laravel? Any backend that can create an Ed25519 signature works. See [Signing](#signing).

## JavaScript API

### Getting the client

Copy [assets/yaziver.js](assets/yaziver.js) into your project, or install it from npm (TypeScript types included):

```bash
npm i yaziver
```

```js
import YaziVer from 'yaziver';
```

### Is YaziVer there?

```js
const status = await YaziVer.check();

if (!status.available) {
  if (status.reason === 'origin_rejected') {
    showMessage('Add this site in YaziVer: My sites → Add');
  } else {
    showMessage(`Start YaziVer, or download it: ${status.downloadUrl}`);
  }
}
```

`check()` never throws. `reason` is `not_running` (not installed or not started; a browser cannot tell these apart) or `origin_rejected`.

### Letting users add your site

If the site is not added on the user's computer yet, give them a link:

```js
const status = await YaziVer.check();

if (status.reason === 'origin_rejected') {
  link.href = YaziVer.addSiteLink('your-public-key');
  link.target = '_blank';
  link.textContent = 'Allow this site to print';
}
```

The link opens YaziVer with the add form filled in: your address and public key. The user chooses a printer and clicks **Add**. Nothing is added without that click, a link cannot carry a private key, and it cannot change a site that is already added.

You can also get such a link from the management page, with the **Share** button next to a site.

### Creating a client

```js
const pb = new YaziVer({
  signer,            // (message, request) => base64 signature (or a Promise of one). Required for signed sites
  url,               // string or string[]; tried in order. Optional
  timeout: 60000,    // per-request timeout in ms. Optional
});
```

Default URLs, in order: `wss://localhost:8181/ws`, `ws://localhost:8182/ws`, `ws://127.0.0.1:8182/ws`.

### Methods

| Method | Returns |
|---|---|
| `connect()` | `{ name, version, origin, signatureRequired, url }`. Optional: every call connects on demand |
| `disconnect()` | Closes the connection |
| `connected` | `true` while the socket is open (property) |
| `info` | What the service said on connect (`connect()`'s result), or `null` (property) |
| `on(event, fn)` / `off(event, fn)` | Subscribes to / unsubscribes from an event (`hello`, `close`). Chainable |
| `getInfo()` | `{ name, version, os, arch }` |
| `listPrinters()` | `[{ name, kind, isDefault, address? }]`; `kind` is `system`, `network` or `alias` |
| `getDefaultPrinter()` | Printer name or `null`. If the site is locked to a printer, that printer |
| `printRaw(printer, data, opts?)` | `{ printer, bytes, copies, jobId?, status }` |
| `printPdf(printer, pdf, opts?)` | `{ printer, bytes, copies, jobId?, status }` |
| `printPdfUrl(printer, url, opts?)` | Downloads the PDF with same-origin cookies, then prints it |
| `call(name, params)` | Low-level protocol call |
| `YaziVer.addSiteLink(publicKey, opts?)` | Static. Link that opens the pre-filled "add site" form. `opts`: `{ site, port }` |
| `YaziVer.check(opts?)` | Static. `{ available: true, version }` or `{ available: false, reason, downloadUrl }` |
| `YaziVer.Error` | Static. The class of every error: `e.code`, `e.message`, `e.outcomeUnknown` |

`status` says how far the job got: `queued` (the system print queue accepted it) or `sent` (every byte reached the network printer). Neither means the paper has come out: a printer can still be out of labels, jammed or offline. YaziVer cannot see that.

`signer` gets `request` = `{ call, id, timestamp, params }` as a second argument. `params` is the exact JSON that is sent, so your server can check it before signing (see the Laravel example).

### Options

| Option | Applies to | Description |
|---|---|---|
| `copies` | raw, PDF | 1 to 999. Default 1 |
| `jobName` | raw, PDF | Name in the print queue, up to 120 characters. Ignored for network printers and for PDFs on Windows |
| `charset` | raw (text only) | Encodes the text before sending, e.g. `windows-1254`. Default UTF-8 |
| `options` | PDF | Platform-specific print options, see below |

`data` for `printRaw` is a string, `Uint8Array`, `ArrayBuffer` or byte array. `pdf` for `printPdf` is a base64 string, `Blob`, `Uint8Array` or `ArrayBuffer`.

### Examples

```js
// Label (ZPL)
await pb.printRaw('Zebra', '^XA^FO50,50^A0N,40,40^FDHello^FS^XZ', { copies: 3, jobName: 'Order 42' });

// Receipt with Turkish characters
await pb.printRaw('Receipt', 'Şeker 10,00 TL\n', { charset: 'windows-1254' });

// Binary ESC/POS
await pb.printRaw('Receipt', new Uint8Array([0x1b, 0x40, 0x0a]));

// PDF, macOS/Linux (CUPS options)
await pb.printPdf('HP', blob, { options: { media: 'A4', 'fit-to-page': true } });

// PDF, Windows (SumatraPDF settings)
await pb.printPdf('HP', blob, { options: { paper: 'A4', fit: true } });

// Error handling
try {
  await pb.printPdfUrl('HP', '/invoices/42/pdf');
} catch (e) {
  if (e.outcomeUnknown) {
    // Timeout or dropped connection: the job may have printed. Do not retry blindly.
    askUser('Did the invoice print?');
  } else {
    console.error(e.code, e.message);
  }
}

pb.on('close', ({ code, reason }) => console.warn('Disconnected', code, reason));
```

PDF options are passed to CUPS as `-o key=value` and to SumatraPDF as `-print-settings` (`true` becomes the bare key, `false` is omitted). Values cannot contain whitespace or commas.

A PDF sent to a **network** printer is streamed as is, so the printer itself must understand PDF, and `options` are not applied.

### Framework examples

Ready-to-copy files. Each one has its setup steps at the top; all of them use [assets/yaziver.js](assets/yaziver.js). The Angular component comes with [its service](examples/angular/yaziver.service.ts).

| Framework | File |
|---|---|
| HTML | [examples/html/index.html](examples/html/index.html) |
| JavaScript (ES module) | [examples/javascript/print.js](examples/javascript/print.js) |
| Vue 3 | [examples/vue/YaziVerPrint.vue](examples/vue/YaziVerPrint.vue) |
| React | [examples/react/YaziVerPrint.jsx](examples/react/YaziVerPrint.jsx) |
| Angular 17+ | [examples/angular/yaziver-print.component.ts](examples/angular/yaziver-print.component.ts) |
| Laravel | [examples/laravel/print-example.blade.php](examples/laravel/print-example.blade.php) |

## WebSocket protocol

You only need this if you are not using `yaziver.js`. Connect to `ws://127.0.0.1:8182/ws`. Messages are JSON text frames.

On connect, the server sends:

```json
{ "event": "hello", "data": { "name": "YaziVer", "version": "0.1.0", "origin": "https://mesutkurt.net", "signatureRequired": true } }
```

If the origin is not allowed, the socket is closed with code `4003`.

Request and responses:

```json
{ "id": "1", "call": "printers.list", "params": {}, "timestamp": 1797439314000, "signature": "base64..." }
{ "id": "1", "ok": true, "result": [] }
{ "id": "1", "ok": false, "error": { "code": "printer_not_found", "message": "Printer not found: Zebra" } }
```

`id` is 1-64 characters. `timestamp` and `signature` are needed only when `signatureRequired` is `true`.

| Call | Params |
|---|---|
| `agent.info` | `{}` |
| `printers.list` | `{}` |
| `printers.default` | `{}` |
| `print.raw` | `{ printer, data, encoding?, charset?, copies?, jobName? }`; `encoding` is `plain` (default), `base64` or `hex` |
| `print.pdf` | `{ printer, data, copies?, jobName?, options? }`; `data` is base64 |

### Signing

Sign the following four lines, joined with `\n`, using Ed25519, and send the 64-byte signature as base64:

```
<call>
<id>
<timestamp in milliseconds>
<lowercase hex SHA-256 of the params JSON, byte for byte as sent>
```

The private key produced by YaziVer is in libsodium format (64 bytes, base64) and can be passed directly to `sodium_crypto_sign_detached()`. Every signature can be used once.

## Error codes

| Code | Meaning |
|---|---|
| `connect_failed` | Could not reach YaziVer |
| `connect_timeout` | YaziVer did not answer within 5 seconds |
| `disconnected` | The connection closed while a request was pending (or before it could be sent) |
| `timeout` | No response within the client's `timeout` |
| `signer_failed` | The `signer` did not return a signature |
| `origin_rejected` | The site is not allowed on this computer |
| `signer_missing` | The site requires signatures but no `signer` was given |
| `insecure_context` | Signing needs a page served over HTTPS or from localhost |
| `signature_required` | The request has no `timestamp` or `signature` |
| `signature_invalid` | The signature does not verify against the site's public key |
| `signature_expired` | The timestamp is outside the allowed clock difference |
| `replay` | The signature was already used |
| `busy` | Too many signed requests in a short time (more than 100,000 within the clock window); try again shortly |
| `printer_not_found` | No printer with that name |
| `printer_not_allowed` | The site is locked to another printer |
| `direct_network_disabled` | A `tcp://` address was used while `allow_direct_network` is off |
| `network_error` | Could not connect or write to the network printer |
| `print_failed` | CUPS, the Windows spooler or SumatraPDF reported an error, or is not installed |
| `print_timeout` | CUPS or SumatraPDF did not finish in time (30 s for queries, 2 min to submit a job, 5 min for SumatraPDF) and was stopped. The job may still be in the queue |
| `fetch_failed` | `printPdfUrl` could not download the PDF |
| `bad_data` | Empty or undecodable data, unknown charset, or not a PDF |
| `bad_params` | Invalid parameters, `copies` or PDF options |
| `bad_request` | Malformed message |
| `unknown_call` | Unknown `call` |
| `internal` | Unexpected error inside YaziVer |

For `timeout` and `disconnected` on a `print.*` call, `e.outcomeUnknown` is `true`: the answer was lost, not necessarily the job. Retrying may print twice (a second label, a second receipt). `network_error` says in its message whether nothing was sent (could not connect) or how many copies were fully sent before the failure.

## Command line

On macOS the binary is inside the app: `/Applications/YaziVer.app/Contents/MacOS/yaziver`.

| Command | Description |
|---|---|
| `yaziver` | Tray app on macOS/Windows, service on Linux |
| `yaziver app` | Tray app (macOS/Windows) |
| `yaziver run` | Service only, no UI |
| `yaziver ui` | Service + management page URL |
| `yaziver setup [--skip-trust]` | Create config and certificates, trust the certificate |
| `yaziver add-site <origin...>` | Add a site and generate a new key pair |
| `yaziver add-site <origin...> --public-key <K>` | Add a site with an existing public key |
| `yaziver add-site <origin...> --unsigned` | Add a site without signatures (internal network / development only) |
| `yaziver keygen` | Generate a key pair without touching the config |
| `yaziver printers` | List printers |
| `yaziver trust-ca` / `untrust-ca` | Trust / untrust the local certificate |
| `yaziver status` | Show config path, addresses, certificates and sites |

Global options: `-c, --config <file>`, `-h, --help`, `-V, --version`. Log level is controlled with `RUST_LOG` (e.g. `RUST_LOG=debug yaziver run`).

On the command line, origins include the scheme: `yaziver add-site https://mesutkurt.net https://www.mesutkurt.net`.

## Configuration

`config.toml` is looked up in this order:

1. the file given with `--config`
2. `config.toml` next to the executable (portable install)
3. the OS config folder:
   - macOS: `~/Library/Application Support/yaziver/`
   - Windows: `%APPDATA%\yaziver\`
   - Linux: `~/.config/yaziver/`

Certificates are kept in `certs/` next to the config file. A commented template is in [config.example.toml](config.example.toml).

```toml
listen = "127.0.0.1:8182"
max_message_mb = 64
max_clock_skew_secs = 300
allow_direct_network = false
check_updates = true

[tls]
enabled = true
listen = "127.0.0.1:8181"

[pdf]
# sumatra_path = "C:/Program Files/SumatraPDF/SumatraPDF.exe"

[[sites]]
origin = "https://mesutkurt.net"
require_signature = true
public_key = "base64-public-key"
printer = "Zebra"

[[network_printers]]
name = "Warehouse-Zebra"
address = "192.168.1.50:9100"

[[aliases]]
name = "label"
printer = "Warehouse-Zebra"
```

The `public_key` above is a placeholder; use a real one (`yaziver keygen`).

| Key | Default | Description |
|---|---|---|
| `listen` | `127.0.0.1:8182` | Address of the `ws://` server |
| `max_message_mb` | `64` | Maximum size of one message, 1-1024 MB. Raise it for very large PDFs |
| `max_clock_skew_secs` | `300` | Allowed clock difference for signed requests, 10 to 86400 seconds |
| `allow_direct_network` | `false` | Allow printing to any `tcp://host:port` sent by a site |
| `check_updates` | `true` | Ask GitHub once a day whether a newer version exists (tray app and `yaziver ui`). Only the version number is fetched; see [Updates](#8-updates) |
| `tls.enabled` | `true` | Run the `wss://` server |
| `tls.listen` | `127.0.0.1:8181` | Address of the `wss://` server. Must differ from `listen` |
| `tls.cert`, `tls.key` | unset | Use your own certificate instead of the generated one. Set both |
| `pdf.sumatra_path` | auto-detected | Path to SumatraPDF (Windows) |
| `sites[].origin` | required | `scheme://host[:port]`, without a path |
| `sites[].require_signature` | `false` | Require signed requests. Needs `public_key` |
| `sites[].public_key` | unset | Ed25519 public key, base64 |
| `sites[].printer` | unset | Lock the site to this printer. Unset means all printers |
| `network_printers[].name` | required | Name that sites use to address the printer |
| `network_printers[].address` | required | `host:port` |
| `aliases[].name` | required | Name that sites print to |
| `aliases[].printer` | required | System or network printer it stands for on this computer |

If the file has no `sites` at all, the two default `localhost` entries apply.

In `origin`, `*` matches the scheme, one subdomain level or the port: `*://localhost:*`, `https://*.mesutkurt.net`. `https://*.mesutkurt.net` does not match `https://mesutkurt.net` or `https://a.b.mesutkurt.net`. The first matching entry wins.

Sites, network printers and aliases are picked up while running; open connections of a site that was removed or changed are closed (`4003` / `1012`), and the client reconnects with the new rules. Addresses, TLS, `max_message_mb` and `max_clock_skew_secs` need a restart.

A config that cannot be used (bad TOML, unknown printer in an alias, a signed site without a key, …) stops the service with the reason. Risky but valid settings, such as listening on a non-loopback address, an unsigned site that is not `localhost`, or `allow_direct_network`, are logged as warnings at start and on every reload. Config changes made by YaziVer are written atomically (temporary file + rename), so a crash never leaves half a file.

## HTTPS / wss and certificates

YaziVer serves both `ws://` (8182) and `wss://` (8181). Chrome, Edge and Firefox can use `ws://` on localhost; Safari and stricter environments need `wss://`, which requires the local certificate to be trusted.

- The certificate authority is created on your computer and never leaves it. It is valid only for `localhost`, `127.0.0.1` and `::1`.
- The `localhost` certificate renews itself before it expires.
- macOS: trusted in your login keychain.
- Windows: trusted in the user store, no admin rights needed. For Firefox, set `security.enterprise_roots.enabled` to `true` in `about:config`.
- Linux: added to the Chrome and Firefox NSS databases using `certutil`.

## Security

- Only listed origins can connect.
- On sites with a key, every request is signed with Ed25519. Timestamps outside the allowed window (±5 minutes by default) and reused signatures are rejected.
- The service listens on `127.0.0.1` by default and checks the `Host` header against DNS rebinding.
- Sites can reach only the network printers defined in the config, unless `allow_direct_network` is enabled.
- The management page runs on a random local port and requires a token that changes on every launch.
- The local certificate authority is name-constrained to `localhost`, `127.0.0.1` and `::1`.
- Limits: 128 open connections, 4 requests in progress per connection and 32 in total (others wait), `max_message_mb` per message. System print commands are stopped after their time limit.
- On quit (tray menu, Ctrl+C or SIGTERM) YaziVer stops taking new work and waits up to 15 seconds for running jobs, so a label is not cut in half.

The threat model, what each check protects against and what it does not, is in [docs/SECURITY_MODEL.md](docs/SECURITY_MODEL.md). To report a vulnerability, see [SECURITY.md](SECURITY.md).

> [!WARNING]
> The default config allows **any page served from `localhost` or `127.0.0.1` on any explicit port to print without a key**. On production computers, delete the `*://localhost:*` and `*://127.0.0.1:*` sites. The demo page stops working once they are deleted.

## Troubleshooting

| Problem | Solution |
|---|---|
| `connect_failed` | Check that YaziVer is running on that computer: http://localhost:8182 should return its name and version |
| `origin_rejected` | Add the site on that computer. The scheme, subdomain (`www.`) and port must match |
| `printer_not_found` | Compare the name with `yaziver printers`; it must match exactly |
| `printer_not_allowed` | The site is locked to another printer. Edit the site |
| `signature_invalid` | The private key on the server does not match the public key on the computer |
| `signature_expired` | Check the clock of the computer |
| Browser asks about local network access | Click **Allow** |
| Works in Chrome but not in Safari | Safari needs `wss://`. Run `yaziver trust-ca` |
| PDF does not print on Windows | `SumatraPDF.exe` must be next to `yaziver.exe`; packages up to 0.4.0 do not include it. Update YaziVer, or set `pdf.sumatra_path` |
| A label printed twice | The page retried after `timeout`/`disconnected`. Check `e.outcomeUnknown` before retrying, see [Error codes](#error-codes) |
| Menu says **Not running** | Usually port 8182 is taken by another program. Change `listen`, restart, and pass the new address as `url` to the client |

## Uninstalling

**Windows, installed with `YaziVer-setup.exe`:** open **Settings → Apps → Installed apps** and uninstall YaziVer. This also removes the certificate trust (Windows asks you to confirm) and start at login. You are asked whether to delete your sites, certificates and print history too.

**Otherwise:**

1. Turn off **Start at login** in the menu, then choose **Quit**.
2. Remove the certificate trust: `yaziver untrust-ca`
3. Delete the app or binary.
4. Delete the config folder listed under [Configuration](#configuration). This removes your sites and certificates.

## Development

Install [Rust](https://rustup.rs), then:

```bash
cargo test                # unit + integration tests (fake printers, no hardware needed)
cargo build --release     # target/release/yaziver  (.exe on Windows)
cargo run -- ui           # run locally with the management page
npm test                  # JavaScript client tests (Node 20+)
npm run typecheck         # TypeScript definitions
```

See [CONTRIBUTING.md](CONTRIBUTING.md) for the full list of checks, and [docs/HARDWARE_TESTING.md](docs/HARDWARE_TESTING.md) for what must be tested on real printers.

### Building the macOS app

```bash
cargo build --release
APP=dist/YaziVer.app
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp target/release/yaziver "$APP/Contents/MacOS/"
cp assets/icons/icon.icns "$APP/Contents/Resources/"
cat > "$APP/Contents/Info.plist" <<'EOF'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>YaziVer</string>
  <key>CFBundleIdentifier</key><string>net.mesutkurt.yaziver</string>
  <key>CFBundleExecutable</key><string>yaziver</string>
  <key>CFBundleIconFile</key><string>icon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>0.1.0</string>
  <key>LSUIElement</key><true/>
</dict></plist>
EOF
codesign --force -s - "$APP"   # ad-hoc signature
```

The result is for the architecture you build on.

### Building the Windows installer

[installer/yaziver.iss](installer/yaziver.iss) is an [Inno Setup 6](https://jrsoftware.org/isinfo.php) script. The `windows` job in [build.yml](.github/workflows/build.yml) prepares the folder it packs, builds the installer and tests installing and uninstalling. To get an installer from a branch, run that workflow by hand and download the `windows` artifact.

### CI

[.github/workflows/ci.yml](.github/workflows/ci.yml) runs on every push and pull request: formatting, Clippy, unit and integration tests and a release build on Linux, macOS and Windows; the JavaScript tests, the TypeScript definitions and the npm package contents; and `cargo audit`.

[.github/workflows/build.yml](.github/workflows/build.yml) builds packages for Windows x64 (zip and installer), macOS (universal) and Linux x64. It runs on `v*` tags or manually, and uploads the packages as workflow artifacts. A `v*` tag also publishes them as a GitHub Release with `SHA256SUMS.txt` and a signed build provenance attestation. To check a download:

```bash
shasum -a 256 -c SHA256SUMS.txt --ignore-missing
gh attestation verify YaziVer-macos.zip --repo crazymesut/yaziver
```

### Project layout

| Path | Contents |
|---|---|
| `src/` | The app: server, protocol, security, printing, tray, management page backend |
| `assets/yaziver.js` | JavaScript client |
| `assets/ui.html`, `assets/demo.html` | Management and demo pages, embedded in the binary |
| `assets/lang/` | Translations, one JSON file per language. To add a language, copy `en.json` to `xx.json`, translate it and rebuild |
| `assets/icons/` | App, tray and Windows icons |
| `installer/` | Windows installer script and the SumatraPDF license |
| `examples/` | HTML, JavaScript, Vue, React, Angular and Laravel examples |
| `tests/` | Integration tests (real service, fake printers) and `tests/js/` client tests |
| `docs/` | Architecture, security model, hardware test checklist |
| `config.example.toml` | Config template, also embedded in the binary |

## License

[MIT](LICENSE)

The Windows packages also contain an unmodified copy of [SumatraPDF](https://github.com/sumatrapdfreader/sumatrapdf), a separate program under the GPLv3. See [installer/SumatraPDF-LICENSE.txt](installer/SumatraPDF-LICENSE.txt).

## Author

**Mesut KURT**, [mesutkurt.net](https://mesutkurt.net)
