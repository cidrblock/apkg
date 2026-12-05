---
title: Installation
description: Install apkg from PyPI, a release binary or source.
---

## From PyPI

The PyPI package is `ansible-apkg` (`apkg` on PyPI is an unrelated tool).
It contains the same static binary as the GitHub release and installs only
the `apkg` command.

```sh
uv tool install ansible-apkg
# or: pipx install ansible-apkg / pip install ansible-apkg
```

Update it with `uv tool upgrade ansible-apkg` or `pip install -U ansible-apkg`.

## Release binary

Every [release](https://github.com/cidrblock/apkg/releases) has static
binaries for Linux (x86_64 and aarch64, musl) and macOS (x86_64 and arm64),
each with a `.sha256`.

```sh
wget https://github.com/cidrblock/apkg/releases/download/v0.14.0/apkg-0.14.0-x86_64-unknown-linux-musl.tar.gz
tar xzf apkg-0.14.0-x86_64-unknown-linux-musl.tar.gz
sudo mv apkg-0.14.0-x86_64-unknown-linux-musl/apkg /usr/local/bin/
apkg --version
```

A release binary updates itself; see [Updates](/apkg/reference/updates/).

## From source

```sh
cargo install --git https://github.com/cidrblock/apkg
```

Needs current stable Rust. TLS is rustls, so no OpenSSL.

## Check your setup

```sh
apkg doctor --registry quay.io/YOUR_USER
```

`doctor` checks podman and its rootless setup (subuid/subgid), the
toolchain image, host tools, QEMU emulation for non-native `--platform`s,
registry credentials and reachability, and collections on ansible-core's
collections path that would shadow a venv. It exits non-zero on a failure.
