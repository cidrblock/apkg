---
title: Toolchain runtime
description: Where ansible-builder and ansible-galaxy run, on the host or in the apkg-toolchain container.
---

apkg builds with `ansible-builder` and `ansible-galaxy`. They run from
your `PATH` or inside `apkg-toolchain`, a small container released with
apkg.

| `--runtime` | Behaviour |
|---|---|
| `auto` (default) | The host `PATH` if the needed tool is there (for CI already running in `apkg-toolchain`), otherwise the container. |
| `container` | Always `podman run --rm` the toolchain image. |
| `host` | Always the host `PATH`; fails if the tool is missing. |

In container mode:

- the project is mounted at `/workspace` (with `:Z` on SELinux-enforcing
  hosts);
- `--userns=keep-id` is added on rootless Linux, so outputs are owned by
  you;
- `ANSIBLE_GALAXY_SERVER_*` variables are passed through by name, so their
  values never appear on a command line.

The image defaults to `ghcr.io/cidrblock/apkg-toolchain:<apkg version>`
(amd64 and arm64), released from the same tag as the binary. Override it
with `--toolchain-image`, `APKG_TOOLCHAIN_IMAGE` or `[toolchain] image` in
`apkg.toml`, or build your own from
[`Containerfile.toolchain`](https://github.com/cidrblock/apkg/blob/main/Containerfile.toolchain).
