# Vendored tinyasr

- Source: https://github.com/dkaraush/tinyasr
- Commit: `8bdecc4d2bdd3eb53f3c7961372f8b102ea86dd0`
- Licence: GPL-3.0-or-later with an additional permission for app stores
  (`LICENSE`, `LICENSE-EXCEPTION.md`).
- Taken: `Cargo.toml`, `src/`, `include/` is not needed (no C API used), the two
  licence files. Unchanged.

The repository also holds over 1 GB of models and training code, which is why
it is copied here instead of being a git dependency (Cargo would clone all of
it). To update:

    git clone --filter=blob:none --no-checkout --depth 1 https://github.com/dkaraush/tinyasr
    git -C tinyasr sparse-checkout set --no-cone /Cargo.toml /LICENSE /LICENSE-EXCEPTION.md /src/
    git -C tinyasr checkout <commit>

There is no build script upstream. Read the changes before copying them in.
