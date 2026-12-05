---
title: Build and publish
description: Build EEs and collections locally, push them with portal metadata, and inspect the result.
---

```sh
apkg build                                  # .apkg-out/: image or tarball, plus catalog.json
apkg publish --registry quay.io/me          # build, then push with annotations and catalog
apkg publish --registry quay.io/me --dry-run
apkg inspect localhost/ee/my-ee:1.0         # catalog.json of a local image
apkg inspect ./acme-demo-1.0.0.tar.gz       # ... or of a collection tarball
```

## build

- **Collections:** `ansible-galaxy collection build` from a staged copy of
  the source (so `.apkg-out` and `.git` never end up in the tarball), then
  `catalog.json`, in `.apkg-out/`.
- **EEs:** `ansible-builder create`, `podman build --format oci`, then an
  introspection pass in the built image (`--network=none --pull=never`)
  that writes `catalog.json`: OS release, Python version and packages,
  ansible-core, collections, and system packages (rpm, dpkg or apk).
  `--no-introspect` skips it.
- A local EE is tagged `localhost/ee/<name>:<tag>`, or under `--registry`
  when given, so it never shadows a remote image.
- Intermediate files (build context, staged source) are removed unless
  `--keep-build-dir`.

## publish

Runs `build`, then pushes to the registry. Collections can also go to
Galaxy, Automation Hub or Galaxy NG with `--server`; see
[Publishing collections](/apkg/publishing/collections/).

- **Collections** go to the registry as an OCI artifact: the tarball, its `MANIFEST.json` as
  config, the README as a second layer, and OCI plus
  `io.ansible.collection.*` annotations.
- **EEs** as an OCI image, then the catalog per `[ee] catalog`: summary
  annotations on the image manifest, a referrer artifact holding the full
  `catalog.json`, or both (the default).

`.apkg-out/` is removed after a successful publish unless
`--keep-build-dir`. `--dry-run` builds and shows what would be pushed.
`--insecure` talks plain HTTP to a local registry. The full layout is in
[Registry layout](/apkg/reference/registry-layout/).

## inspect

Prints `catalog.json` for a local EE image or a collection `.tar.gz`.
`--pull` lets podman pull an image that is not local.

## Tags

The EE tag comes from `--tag`, else `[ee] version` in `apkg.toml`, else
`latest`. A collection's tag is its version. Tags are made OCI-safe
(`1.0.0+build` becomes `1.0.0_build`).

## Registry credentials

Read from Podman and Docker auth files, in Podman's order:
`$REGISTRY_AUTH_FILE`, `$XDG_RUNTIME_DIR/containers/auth.json`,
`~/.config/containers/auth.json`, then `$DOCKER_CONFIG/config.json` or
`~/.docker/config.json`. Inline `auth`, `username`/`password`,
`identitytoken` and Docker credential helpers all work. Log in with
`podman login` as usual.
