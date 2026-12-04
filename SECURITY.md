# Security

Pro Elite Sample Browser runs entirely on your computer. It makes no network connections,
has no accounts, and collects nothing. It reads your audio files and its own
cache files; it never modifies, moves or deletes your samples.

## Reporting a vulnerability

Please report security problems privately through GitHub:
**Security → Report a vulnerability** on this repository. Don't open a public
issue for them.

Examples of what counts: a crafted audio or cache file that crashes the app,
hangs it, or makes it read or write outside what it should.

## How the code is kept safe

- No `unsafe` code in the app itself (enforced by the compiler).
- Audio files and cache files are treated as untrusted: malformed input is
  rejected or skipped, never trusted, and tests feed damaged files to the
  readers.
- Every pull request runs the tests on macOS, Windows and Linux, and checks
  all dependencies for known vulnerabilities and license problems
  (`deny.toml`). Dependabot proposes updates weekly.
- Release builds are made by GitHub Actions from a tagged commit, only after
  the checks pass.
