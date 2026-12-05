---
title: Contributing
description: Build, test, document and release apkg.
---

```sh
scripts/dev/check.sh                         # fmt, clippy -D warnings, tests
zot serve scripts/dev/zot.json &             # local registry on :5000
APKG_TEST_REGISTRY=127.0.0.1:5000 cargo test --test registry
```

- Unit tests need nothing external. `tests/cli.rs` drives the binary with a
  stand-in `ansible-galaxy`.
- CI also runs the registry tests against `distribution/registry` (fallback
  referrers) and zot (native referrers), builds the toolchain image to
  publish a real collection and EE end to end, and builds a multi-platform
  EE under QEMU.
- Every change passes `cargo fmt`, `cargo clippy -- -D warnings` and
  `cargo test`, and adds tests with new behaviour.

## Documentation

This site is in `docs/` (Astro Starlight, Node 22):

```sh
cd docs
npm ci
npm run dev                      # http://localhost:4321/apkg/
```

- Pages are Markdown under `docs/src/content/docs/`; the sidebar is in
  `docs/astro.config.mjs`.
- The [command reference](/apkg/reference/cli/) is generated from the
  binary: after changing a command or option, run
  `cargo build && python3 docs/scripts/cli_reference.py`. CI fails when it
  is stale.
- Pull requests build the site; pushes to `main` publish it to GitHub
  Pages.

## Releases

Create a GitHub release (or push a tag) named `vX.Y.Z`, matching
`Cargo.toml`, with no dot after the `v`. Actions then:

1. builds the binaries (Linux musl x86_64 and aarch64, macOS x86_64 and
   arm64) with `.sha256` files;
2. publishes `ghcr.io/cidrblock/apkg-toolchain:X.Y.Z` (amd64 and arm64);
3. builds the `ansible-apkg` wheels from those binaries and, once PyPI
   trusted publishing is enabled (`PYPI_PUBLISH`), uploads them;
4. attaches everything to the GitHub release.
