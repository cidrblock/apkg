---
title: "Configuration: apkg.toml"
description: Every apkg.toml key with its default, and how flags and environment variables override it.
---

`apkg.toml` is optional and lives in the project directory (`--path`).
Precedence: command-line flag, then environment variable, then
`apkg.toml`, then the default. Unknown keys are rejected. Every key below
shows its default.

```toml
[project]
type = "ee"                          # ee | collection; default: detected
                                     # needed only if both manifests exist

[registry]
url = "registry.internal/platform"   # no default; required for publish
insecure = false                     # plain HTTP, no TLS verification
ee_path = "ee/{name}"
collection_path = "collections/{namespace}/{name}"

[toolchain]
image = "ghcr.io/cidrblock/apkg-toolchain:<version>"
runtime = "auto"                     # auto | container | host

[ee]
name = "<directory name>"
version = "latest"                   # image tag
description = "..."
maintainers = ["Jane <jane@example.com>"]
catalog = "both"                     # both | referrer | annotations | none
annotation_prefix = "io.ansible.ee"
max_collections_annotation = 8192    # bytes; longer lists are truncated
catalog_artifact_type = "application/vnd.ansible.ee.catalog.v1+json"
platforms = []                       # e.g. ["linux/amd64", "linux/arm64"]; empty = native only

[collection]
artifact_type = "application/vnd.ansible.collection"
config_media_type = "application/vnd.ansible.collection.manifest.v1+json"
layer_media_type = "application/vnd.ansible.collection.tar+gzip"
include_readme = true                # README as a second layer
readme_media_type = "text/markdown"
annotation_prefix = "io.ansible.collection"

[annotations]                        # added to every pushed manifest
"com.example.team" = "platform"
```

The registry URL may include a path prefix (`registry.internal/platform`).
quay.io has no nested repositories; use `ee_path = "{name}"` there.

## `[[source]]`

Where `apkg install` looks for collections, in order. Without any
`[[source]]`, the registry and then the `ansible.cfg` servers are used;
see [Sources](/apkg/installing/sources/).

| Key | Meaning |
|---|---|
| `type` | `registry`, `galaxy`, or `ansible-cfg` (every server ansible-galaxy would use) |
| `name` | Label in output and for `--server`; defaults to the URL's host |
| `url` | Registry `host[/prefix]` or Galaxy server URL (not for `ansible-cfg`) |
| `namespaces` | Only these namespaces come from this source, and only from it |
| `insecure` | Registry: plain HTTP. Galaxy: skip TLS verification |
| `token_env` | Galaxy: the environment variable holding the API token |
| `auth_url` | Galaxy: token exchange URL (Automation Hub's SSO); `token_env` then holds the offline token |

```toml
[[source]]
type = "registry"
url = "registry.internal/platform"
namespaces = ["acme"]

[[source]]
type = "ansible-cfg"
```
