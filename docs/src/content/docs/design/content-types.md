---
title: Content types
description: How apkg models each kind of Ansible content (EEs, collections, and future types such as AI skills, AI plugins and automation flows) so a new type plugs in without changing the command line.
---

apkg packages several kinds of Ansible content today and is meant to
package every Ansible content type that comes later. Each kind is a
**content type**: one descriptor and one implementation, listed in a
single table. Detection, `apkg.toml`, flag checks and the `build` and
`publish` commands all go through that table.

## Today

| Type | `[project] type` | Manifest | Built with | Published to |
|---|---|---|---|---|
| Execution environment | `ee` | `execution-environment.yml` | ansible-builder + podman | OCI registry (image, catalog referrer) |
| Collection | `collection` | `galaxy.yml` | ansible-galaxy | OCI registry (artifact), Galaxy, Automation Hub |

## What a content type defines

In code (`src/content.rs`), a type is a `ContentType` descriptor plus an
implementation of the `Content` trait:

| Part | Meaning |
|---|---|
| `id` | Name in `apkg.toml` `[project] type` and in `--json` reports |
| `manifests` | Files that mark a project of this type, in priority order |
| `parse` | Reads and validates the manifest into a project |
| `tool` | External tool the toolchain must provide, if any |
| `multi_platform` | Whether `--platform` applies |
| `galaxy` | Whether `--server` (Galaxy, Automation Hub) applies |
| `Content::build` | Builds locally and reports what was produced |
| `Content::publish` | Builds and publishes to the requested targets |

Registry layout and media types stay configurable per type in
`apkg.toml` (`[registry] *_path`, `[collection]`, `[ee]`), as today.

## Choosing the type

apkg detects the type from the manifests in `--path`. When a directory
holds manifests for more than one type, set it explicitly:

```toml
[project]
type = "collection"
```

## Adding a type

1. Add `src/content/<type>.rs` with its `ContentType` descriptor, manifest
   parser and `Content` implementation, and list it in `content::TYPES`.
2. Add its project variant to `detect::Project`.
3. Give it OCI media types and a registry path template with documented
   defaults, configurable in `apkg.toml`.
4. Document where `apkg install` puts it (below), then add install
   support.

`apkg build`, `apkg publish`, detection and flag validation pick the new
type up without other changes.

## Future types

Planned direction, not yet built (see the [roadmap](/apkg/design/roadmap/)):

- **AI skills and AI plugins** for Ansible.
- **Automation orchestrator flows**, once their format and runtime are
  settled.
- Any later Ansible content type.

Principles for new types:

- **OCI first.** Galaxy serves collections and roles only, so new types
  are published to OCI registries, with a catalog record so Automation
  Portal can index every type the same way.
- **Adopt existing formats.** Where an ecosystem already defines a
  packaging format (for example for AI agent skills or plugins), apkg
  packages Ansible content in that format rather than inventing its own.
- **Signed by default.** Types that run code or take actions (plugins,
  flows) carry provenance and signatures; verification is part of install.
- **Install location is per type.** Collections go into a virtualenv or
  collections directory; skills and plugins go where their host reads
  them; flows go where their runtime reads them.
- **Scope.** Ansible-related content only. apkg is not a general package
  manager.
