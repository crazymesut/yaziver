# Hardware testing

The automated tests use a fake TCP printer and fake `lp`/`lpstat`. They prove that YaziVer
sends the right bytes to the right place and handles failures; they cannot prove that a real
printer prints them correctly. This checklist covers what only real hardware can show.

Run it before a release on every platform you ship, and record the results in the release
notes or in an issue (template at the end). Mark anything you could not test as **not
tested**; do not copy results from an earlier release.

## Status

| Platform | Last tested on real hardware | By | Notes |
|---|---|---|---|
| macOS (Apple Silicon) | 2026-12-18, v0.4.0 (partial) | Mesut KURT | #40 ✅ (tray **Updates** submenu, **Check now** says up to date). Also: `brew upgrade --cask yaziver` from 0.3.0 to 0.4.0 worked and the app started. Printing items (#1–#32) and the other update items not recorded yet |
| macOS (Intel) | not tested | | universal build, not run on Intel |
| Windows 10/11 x64 | tested, no problems found | | reported 2026-12-23; test date, version and item results not recorded |
| Linux x64 (CUPS) | not tested on hardware | | CI runs all tests with fake `lp`/`lpstat` |

Update this table when you test.

## Setup

- A label printer reachable over the network (Zebra or compatible, port 9100) and, if you
  have one, the same or another one over USB.
- A receipt printer (ESC/POS), USB or network.
- An office printer that is installed in the system (for PDF).
- The demo page: `http://localhost:8182/demo` (needs the default `localhost` sites).

## Checklist

For each row: what to do, what must happen. ✅ / ❌ / not tested.

### Installation and start

| # | Test | Expected |
|---|---|---|
| 1 | Install from the release package, start | Tray / menu bar icon appears; `http://localhost:8182` shows name and version |
| 2 | `yaziver setup`, then open `https://localhost:8181` in Safari, Chrome, Firefox, Edge | No certificate warning |
| 3 | Start YaziVer again while it runs | The management page opens; there is still one tray icon and the first copy keeps working. `yaziver run` instead reports that the port is in use and exits |
| 4 | Turn on **Start at login**, log out and in | Starts by itself |
| 5 | Windows: start `yaziver.exe` | No console window; `yaziver-cli.exe --version` works in a terminal |

### Raw printing

| # | Test | Expected |
|---|---|---|
| 6 | ZPL label to a network printer (demo page) | Label prints once, correct content |
| 7 | Same, `copies: 3` | Exactly 3 labels |
| 8 | ZPL with `^CI28` and Turkish text `ŞİĞÜÖÇ şığüöç` | Characters print correctly |
| 9 | EPL label (if the printer supports EPL) | Prints |
| 10 | ESC/POS receipt with `charset: 'windows-1254'` and Turkish text | Characters correct on the receipt |
| 11 | ESC/POS binary (`Uint8Array`), including cut command | Cuts paper |
| 12 | Raw job to a **system** (USB) label printer | Prints once; job appears and leaves the system queue |
| 13 | PCL to a laser printer that accepts PCL | Prints |

### PDF

| # | Test | Expected |
|---|---|---|
| 14 | `printPdf` to an office printer, A4, `fit-to-page` (macOS/Linux) or `fit` (Windows) | Prints, scaled to fit |
| 15 | Multi-page PDF, `copies: 2` | Both copies, all pages, collated as the printer does by default |
| 16 | PDF with Turkish text and embedded fonts | Text correct |
| 17 | Large PDF (20+ MB) | Prints; the page waits without a timeout error (raise `timeout` if needed) |
| 18 | Corrupt file that starts with `%PDF-` | Error `print_failed` (or the printer's error page); YaziVer keeps running |
| 19 | Windows: rename `SumatraPDF.exe` (and have none installed), print a PDF | Clear `print_failed` message saying where to put SumatraPDF |

### Failures

| # | Test | Expected |
|---|---|---|
| 20 | Network printer switched off, print | `network_error` "nothing was sent" within ~5 s; no label later when it is switched on |
| 21 | Unplug the network cable of the printer **during** a large job | `network_error` saying how many copies were fully sent |
| 22 | Printer out of paper / cover open, print | YaziVer reports success (`sent` / `queued`); the printer shows the error. Document what happens when it is fixed (most label printers print the buffered job) |
| 23 | System printer paused / offline in the OS | `queued`; job stays in the OS queue |
| 24 | Stop CUPS (`sudo launchctl stop org.cups.cupsd` / `systemctl stop cups`), list printers | Network printers still listed with a warning in the log; system printing fails with a clear error |
| 25 | Windows: stop the Print Spooler service, print to a system printer | `print_failed`, YaziVer keeps running |
| 26 | Quit from the tray **while** a big label job is printing | The job completes before the app exits (up to 15 s) |
| 27 | Sleep the computer with the page open, wake it, print | The client reconnects and prints once |
| 28 | Print 50 labels quickly from two tabs | Exactly 50 labels, none lost or doubled |

### Sites and security (with a real browser)

| # | Test | Expected |
|---|---|---|
| 29 | Open a page from a site that is not added | `origin_rejected`; nothing prints |
| 30 | Signed site with a wrong key on the server | `signature_invalid`; nothing prints |
| 31 | Site locked to `label`, try printing to another printer from the console | `printer_not_allowed` |
| 32 | "Add site" link from another site | The add form opens; nothing is added until **Add** is clicked on the management page |

### Updates (needs a release newer than the installed one)

| # | Test | Expected |
|---|---|---|
| 33 | Install the previous release from its package, open **Updates**, **Check now** | Installed and latest versions shown; **Update** button visible |
| 34 | Click **Update** while a label job is printing | The job completes; the app restarts as the new version and opens **Updates** with "Updated to …"; the menu works; sites and certificates unchanged |
| 35 | Next start after an update | No `.yaziver-old-…` copy left next to the app |
| 36 | Windows: update in a folder with your own `config.toml` | `config.toml` unchanged; `yaziver.exe` and `yaziver-cli.exe` report the new version |
| 37 | Linux: update `yaziver ui` started from a terminal | New version keeps running and prints a new management page address |
| 38 | Homebrew install | No **Update** button; the page says to run `brew upgrade --cask yaziver` |
| 39 | Disconnect the network, click **Update** | Download error; the installed version keeps working unchanged |
| 40 | Tray menu **Updates (vX.Y.Z)**: **Check now**, then switch **Check automatically** off and on | **Check now** shows "up to date" (or the new version item appears and the **Updates** tab opens); the switch and the page's checkbox show the same setting |

### Windows installer

| # | Test | Expected |
|---|---|---|
| 41 | Run `YaziVer-setup.exe` on a computer that never had YaziVer | No admin prompt; YaziVer opens at the end, Windows asks to trust the certificate; a PDF prints without installing anything else |
| 42 | Run it while an unzipped copy runs with **Start at login** on | The old copy closes; sites are kept; after logging in again only the installed copy runs |
| 43 | Uninstall from **Installed apps**, answer **No** | Windows asks to remove the certificate; the program and start at login are gone; `%APPDATA%\yaziver` is still there |
| 44 | Install again after #43 | Sites are back; Windows asks to trust the certificate again; `https://localhost:8181` opens without a warning |
| 45 | Uninstall, answer **Yes** | `%APPDATA%\yaziver` is deleted |

## Report template

```
YaziVer version:
OS and version:            CPU:
Browsers:
Printers (model, connection, language):

Results (number: ✅ / ❌ / not tested, with notes for ❌):

Anything printed twice or not at all:
```
