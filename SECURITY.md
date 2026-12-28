# Security Policy

## Supported Versions

| Version | Supported |
| :--- | :--- |
| `main` (0.1.x) | Yes |

## Reporting a Vulnerability

GlyphForge parses untrusted binary and text font files (`.ttf`, `.otf`, `.woff2`, `.glyphs`, `.ufo`, `.fontra`, `.eps`, `.pdf`, TrueType bytecode). If you discover a crash, out-of-bounds read, infinite loop, or security vulnerability:

1. **Do not** open a public GitHub issue with an exploit or malformed proof-of-concept file.
2. Report it privately with **Report a vulnerability** on the [Security page](https://github.com/syndrixoff/GlyphForge/security) of the repository. If GitHub does not offer that button, open an issue that only asks for a private contact, without any details.
3. Include the affected file format/module, a minimal reproducer, and the Rust/OS environment.

We aim to acknowledge reports within 72 hours and provide a fix or mitigation plan promptly.
