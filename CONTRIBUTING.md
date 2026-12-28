# Contributing to GlyphForge

Thank you for helping with GlyphForge. [AGENTS.md](AGENTS.md) has the module map and the full rules; these are the main ones.

- **Pure Rust, no new crates.** `Cargo.toml` stays limited to `min-engine` and the optional `min-host`. A change that belongs in the [Min SDK](https://github.com/syndrixoff/Min) is made there.
- **Test every change.** A fix or a feature comes with a test that fails without it.
- **No warnings** in the tests and in the desktop build.
- **Look at it.** Check changes of the window or of exported fonts on a picture.
- **Keep the documents current.** After changing actions, regenerate `docs/actions.md`. The manual in the app is `src/studio_ui/docs_view.rs`.

## Build and test

The Min SDK has to lie beside this folder, in `../Min`.

```bash
cargo test --offline --no-default-features
```

```bash
cargo build --offline --features desktop --bin glyphforge
```

```bash
cargo run --offline --no-default-features --bin glyphforge-codemode -- --actions > docs/actions.md
```

## Pull requests

1. Fork the repository and make a branch.
2. Keep commits small, and make sure the tests pass.
3. Open a pull request with the template, and link the issue if there is one.

Contributions are published under the licence of the project, the [GNU General Public License, version 3](LICENSE).
