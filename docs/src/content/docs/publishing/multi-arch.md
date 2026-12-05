---
title: Multi-architecture EEs
description: Publish an EE for amd64 and arm64 under one tag, emulated or on native runners.
---

With platforms (`--platform linux/amd64,linux/arm64` or `[ee] platforms`),
apkg generates the build context once, then for each platform:

1. `podman build --platform <p>`, tagged `<tag>-<arch>` (`1.0-amd64`,
   `1.0-arm64`, `1.0-arm-v7`);
2. introspects that image under its own architecture into
   `.apkg-out/catalog-<arch>.json` (the catalog records `platform`);
3. on publish, pushes `<tag>-<arch>` and attaches its catalog, exactly like
   a single-platform EE.

It then pushes an OCI image index under `<tag>`; podman and other clients
pick their architecture from it. The index carries the build annotations,
`io.ansible.ee.platforms` (`linux/amd64,linux/arm64`) and the first
platform's catalog summary. Its catalog referrer has one
`catalog-<arch>.json` layer per platform, each annotated with
`io.ansible.ee.platform`. The per-platform tags stay in the registry.

## Emulation

Non-native platforms are emulated, which needs QEMU binfmt handlers on
Linux (`qemu-user-static`, or `docker/setup-qemu-action` in GitHub
Actions). `apkg doctor --platform ...` checks for them. A podman machine on
macOS emulates on its own. Emulated builds are slow when pip compiles
wheels.

## Native runners

Build each platform where it is native, then join them:

```yaml
jobs:
  ee:
    strategy:
      matrix:
        include:
          - { platform: linux/amd64, runner: ubuntu-latest }
          - { platform: linux/arm64, runner: ubuntu-24.04-arm }
    runs-on: ${{ matrix.runner }}
    steps:
      - uses: actions/checkout@v4
      - run: apkg publish --platform ${{ matrix.platform }} --no-index --tag 1.0 --registry registry.internal/platform
  index:
    needs: ee
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - run: apkg index --platform linux/amd64,linux/arm64 --tag 1.0 --registry registry.internal/platform
```

`apkg index` reads each `<tag>-<arch>` image, checks that its config really
is that platform, reads its catalog back from the referrer, and pushes the
index with the same annotations and catalog as a single-host build.
