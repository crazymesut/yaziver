## What and why

<!-- What does this change, and why is it needed? Link the issue: Fixes #123 -->

## How it was tested

<!-- Tests added, platforms run on, printers used if relevant. -->

## Checklist

- [ ] `cargo fmt --all -- --check`, `cargo clippy --all-targets --all-features --locked -- -D warnings` and `cargo test --all-targets --all-features --locked` pass
- [ ] `npm test` and `npm run typecheck` pass (if the JavaScript client changed)
- [ ] A fix comes with a test that fails without it
- [ ] Line added to `CHANGELOG.md` under **Unreleased**
- [ ] User-visible text added to all `assets/lang/*.json` files
- [ ] README changes made in both `README.md` and `README.tr.md`
- [ ] No breaking change to the WebSocket protocol or the JavaScript API
- [ ] No private keys, real `config.toml` or certificates committed
