# Contributing

Thanks for helping. YaziVer is small on purpose: one binary, a few dependencies, a
dependency-free JavaScript client. Please keep it that way.

Everyone taking part is expected to follow the [Code of Conduct](CODE_OF_CONDUCT.md).

## Before you start

- For a bug, open an issue with the version, OS, printer and steps. For a security problem,
  follow [SECURITY.md](SECURITY.md) instead.
- For a new feature, open an issue first. Changes that add a dependency, a runtime or a
  background service need a strong reason.
- Do not break the WebSocket protocol or the JavaScript API. Additions are fine; removals and
  changes of meaning need a major version.

## Setup

- Rust stable (`rustup`), Node.js 20 or newer (only for the JavaScript tests).
- macOS / Linux: CUPS is not needed for the tests (they use fake `lp`/`lpstat`).
- Read [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) and, for anything touching sites,
  signatures or printing, [docs/SECURITY_MODEL.md](docs/SECURITY_MODEL.md).

## Checks

CI runs these on Linux, macOS and Windows. Run them before opening a pull request:

```bash
cargo fmt --all -- --check
cargo clippy --all-targets --all-features --locked -- -D warnings
cargo test --all-targets --all-features --locked
npm test
npm run typecheck
cargo audit                      # cargo install cargo-audit --locked
```

Longer randomized run (optional, a few minutes):

```bash
YAZIVER_FUZZ_ITERS=300000 cargo test --release fuzz
```

Coverage (optional):

```bash
cargo install cargo-llvm-cov --locked
cargo llvm-cov --all-targets --summary-only
```

## Writing tests

- Every fix comes with a test that fails without it.
- No physical printer in automated tests: use `FakePrinter` (raw TCP) and the fake CUPS tools
  in `tests/common/mod.rs`. Anything that needs a real printer goes into
  [docs/HARDWARE_TESTING.md](docs/HARDWARE_TESTING.md).
- Integration tests start the real binary on free ports in 20000–29999 with a config in a
  temporary folder. They must not touch the user's real config, certificates or trust store.
- Platform-specific tests are marked with `#[cfg(unix)]` / `#[cfg(windows)]` and say why.

## Style

- `rustfmt` defaults, Clippy clean, no `unsafe` outside the Windows API calls.
- No `unwrap()`/`expect()` on data that comes from a web page, the config file or another
  program; return an error with a message a user can act on.
- Comments explain why, not what.
- User-visible text goes into `assets/lang/*.json` (all five languages; English is the
  fallback). README changes go into both `README.md` and `README.tr.md`.

## Commits and pull requests

- Small, focused commits with [Conventional Commits](https://www.conventionalcommits.org/)
  style messages (`fix:`, `feat:`, `docs:`, `ci:`, `chore:`).
- Add a line to `CHANGELOG.md` under **Unreleased**.
- Never commit private keys, `config.toml` with real keys, or certificates.

## Releases (maintainer)

1. Update the version in `Cargo.toml`, `package.json` and `assets/yaziver.js`
   (`YaziVer.version` and the header comment), run `cargo build` to update `Cargo.lock`.
2. Move the **Unreleased** changelog entries under the new version.
3. Run the hardware checklist in [docs/HARDWARE_TESTING.md](docs/HARDWARE_TESTING.md).
4. Commit, tag `vX.Y.Z`, push the tag. `build.yml` builds the packages, then waits for your
   approval of the `release` environment (Actions → the run → **Review deployments**). After
   approval it signs `SHA256SUMS.txt` for in-app updates, attests and publishes the release.
   The `release` environment must hold the `UPDATE_SIGNING_KEY` secret (the Ed25519 private
   key in PEM form); keep an offline backup of it.
5. Update `Casks/yaziver.rb`: `version` and `sha256` (from the release's `SHA256SUMS.txt`).
6. Publish the npm package if the client changed: `npm publish`.
