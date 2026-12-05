---
title: Registry layout
description: Where apkg pushes EEs, catalogs and collections, and what each manifest holds.
---

| Artifact | Default reference |
|---|---|
| EE | `<registry>/ee/<name>:<tag>` |
| EE catalog | referrer of the EE manifest (untagged) |
| Collection | `<registry>/collections/<namespace>/<name>:<version>` |

`<registry>` may include a path prefix. Tags are made OCI-safe
(`1.0.0+build` becomes `1.0.0_build`; `apkg install` maps it back). Both
path templates are configurable (`ee_path`, `collection_path`).

## Collections

An OCI image manifest with `artifactType`
`application/vnd.ansible.collection`:

- config blob: the tarball's `MANIFEST.json`;
- layer 0: the tarball;
- layer 1: the README (unless `include_readme = false`);
- annotations: `org.opencontainers.image.{title,version,description,authors,licenses,url,source,documentation,created,revision}`
  and `io.ansible.collection.{namespace,name,tags,dependencies,issues}`.

## EEs

The image is built with OCI annotations and labels (`title`, `version`,
`description`, `authors`, `created`, `revision`) and pushed in OCI format.
After introspection, the catalog is attached per `[ee] catalog`:

- **annotations**: the image manifest is pushed again with
  `io.ansible.ee.{ansible-core.version,python.version,os,collections,collections.count,catalog.schema-version}`.
  `collections` is `ns.name:version,...`, cut at a whole entry with
  `collections.truncated=true` when over `max_collections_annotation`.
- **referrer**: `catalog.json` is pushed as an artifact whose `subject` is
  the image manifest. On registries without the referrers API, apkg
  maintains the OCI tag-schema fallback index (`sha256-<digest>`).
- **both** (default) does both; **none** attaches nothing.

Multi-platform EEs add an image index under the tag; see
[Multi-architecture EEs](/apkg/publishing/multi-arch/).

## Catalog

`catalog.json` (`schema_version` 1.0) lists the OS release, Python version
and packages, ansible-core version, installed collections, system packages
(rpm, dpkg or apk) and, for multi-platform builds, the platform. Media
types and annotation prefixes are configurable; the defaults are the design
document's values, pending confirmation against the Automation Portal.
