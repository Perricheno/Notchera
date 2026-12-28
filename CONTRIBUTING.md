# Contributing to Notchera

Thanks for helping.

- **Bugs and ideas:** open an issue. For a bug, say your Windows version, what you did, what you expected and what happened. The log is in `%LOCALAPPDATA%\Notchera`; read it before you attach it, since it can name songs you played.
- **Code:** open a pull request with one change in it. For something large, open an issue first.
- **Before you push:** `cargo test --workspace --release` and the self-test (`notchera.exe --selftest <dir>`). Say what you could not run.
- **Keep it light:** say what your change costs at rest and in download size. The rules are in [AGENTS.md](AGENTS.md).
- **Third-party material:** only what its licence allows. After changing dependencies run `python tools/make_notices.py`.

Contributions are under the [MIT licence](LICENSE).
