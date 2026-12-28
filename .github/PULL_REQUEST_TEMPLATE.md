## Summary

<!-- Describe what this pull request changes and why. -->

Fixes #(issue)

## Type of Change

- [ ] Bug fix (non-breaking change that fixes an issue)
- [ ] New feature (non-breaking change that adds functionality)
- [ ] Font format / OpenType / Hinting / COLRv1 improvement
- [ ] Studio UI / Min SDK / In-app Docs improvement
- [ ] Documentation or repository tooling update

## How Has This Been Tested?

- [ ] `cargo test --offline --no-default-features` passes with 0 failures and 0 warnings
- [ ] `docs/actions.md` regenerated (`glyphforge-codemode --actions`) if actions changed
- [ ] `Cargo.lock` and `../Min` left untouched (unless explicitly approved)
- [ ] Tested on real font files (for example an open source `.ttf`, `.glyphs` or `.fontra` font)

## Checklist

- [ ] My code follows the repository's pure-Rust, minimal-dependency style
- [ ] I have added unit tests covering my changes
- [ ] I have updated relevant docs (`docs/` and/or `src/studio_ui/docs_view.rs`)
