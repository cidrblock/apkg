---
title: CI
description: Publish from GitHub Actions or any CI.
---

apkg behaves well in CI without flags: progress is one line per step start
and end, the update check is off (`CI` is set), and `--json` keeps stdout
parseable.

```yaml
- run: podman login -u "$USER" -p "$TOKEN" registry.internal
- run: apkg publish --registry registry.internal/platform --json > publish.json
```

- Set the registry once with `APKG_REGISTRY` or `[registry] url` in
  `apkg.toml`.
- Running inside `ghcr.io/cidrblock/apkg-toolchain`, `--runtime auto` uses
  the tools already in the image.
- For amd64 and arm64 on native runners, see
  [Multi-architecture EEs](/apkg/publishing/multi-arch/#native-runners).
- `apkg doctor` as a first step fails fast on a missing login or podman
  setup.

[cidrblock/apkg-ee-test](https://github.com/cidrblock/apkg-ee-test) has a
complete workflow that publishes an EE to a local registry and checks the
result.
