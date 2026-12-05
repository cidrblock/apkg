# apkg

Build and publish **Ansible execution environments (EEs)** and **Ansible
collections** to an OCI registry, with the metadata the Automation Portal
needs to discover them.

`apkg` is one static Rust binary. The Python tools it relies on
(`ansible-builder`, `ansible-galaxy`) run either from your `PATH` or inside a
small pinned container, `apkg-toolchain`. Image builds use rootless `podman`
on the host; collection artifacts are pushed natively, with no `oras`.

```text
execution-environment.yml ─► ansible-builder create ─► podman build ─► introspect ─► push image
                                                                                     + catalog (annotations / referrer)
galaxy.yml ───────────────► ansible-galaxy collection build ─────────────────────► push OCI artifact
```

## Install

From PyPI (the package is `ansible-apkg`; `apkg` on PyPI is an unrelated
tool), or a binary from the
[releases page](https://github.com/cidrblock/apkg/releases) (Linux x86_64 /
aarch64, static musl; macOS x86_64 / arm64), or from source:

```sh
uv tool install ansible-apkg        # or: pipx install ansible-apkg / pip install ansible-apkg
cargo install --git https://github.com/cidrblock/apkg
```

A PyPI install is updated with `uv tool upgrade ansible-apkg` or
`pip install -U ansible-apkg`; apkg tells you when one is out and leaves
the binary to pip.

Update a release binary in place:

```sh
apkg self-update            # latest release, if newer
apkg self-update --check    # only report
apkg self-update --version 0.13.0   # a specific version (may be older)
```

When run on a terminal, apkg also checks for a newer release (at most once a
day, 2-second timeout) and asks `apkg 1.4.0 is available (you have 1.3.0).
Update now? [Y/n]`. Yes updates, then runs your command on the new version;
no skips that version for a day. It never asks in CI, with `--json`, or when
stdin/stderr is not a terminal; `APKG_NO_UPDATE_CHECK=1` turns it off.

It downloads the archive for this platform, checks it against the release's
`.sha256`, runs the new binary once, then swaps it in atomically. If the
binary's directory is not writable, rerun with permission to write there
(e.g. `sudo`). A source build on Linux (glibc) takes the static musl
release. `GH_TOKEN`/`GITHUB_TOKEN`, if set, only raise GitHub's rate limit.

Requirements: `podman` for EEs and for the container toolchain. Collections
can build without podman if `ansible-galaxy` is on your `PATH`.

## Quick start

Try it end to end with the example EE in
[cidrblock/apkg-ee-test](https://github.com/cidrblock/apkg-ee-test)
(ansible-core 2.18 + `cisco.ios`). You need Linux with rootless `podman`
(on macOS, a `podman machine`); no Python or Rust.

```sh
# 1. Install apkg (Linux x86_64 shown; other builds are on the releases page)
wget https://github.com/cidrblock/apkg/releases/download/v0.13.0/apkg-0.13.0-x86_64-unknown-linux-musl.tar.gz
tar xzf apkg-0.13.0-x86_64-unknown-linux-musl.tar.gz
chmod +x apkg-0.13.0-x86_64-unknown-linux-musl/apkg
sudo mv apkg-0.13.0-x86_64-unknown-linux-musl/apkg /usr/local/bin/

# 2. Get an EE definition
git clone https://github.com/cidrblock/apkg-ee-test
cd apkg-ee-test

# 3. Log in to the registry (apkg reads podman's credentials)
podman login quay.io

# 4. Preflight
apkg doctor --registry quay.io/YOUR_USER

# 5. Build locally and list what is in the image
apkg build
apkg inspect localhost/apkg-ee-test:0.1.0

# 6. Build and push the image with its catalog
apkg publish --registry quay.io/YOUR_USER

# 7. See what landed, with plain registry GET calls
./show-manifests.sh quay.io/YOUR_USER/apkg-ee-test:0.1.0
```

`show-manifests.sh` in that repo prints the image manifest and its
`io.ansible.ee.*` annotations, the referrers list, the catalog referrer's
manifest and a summary of the catalog. quay.io makes new repositories
private; make it public, or set `REGISTRY_USER`/`REGISTRY_PASSWORD` for the
script.

`apkg` detects the project type from `execution-environment.yml` or
`galaxy.yml` in `--path` (default `.`). A directory with both is an error.

## Commands

| Command | What it does |
|---|---|
| `apkg build [--path DIR] [--tag TAG] [--runtime auto\|container\|host] [--no-introspect] [--registry R] [--keep-build-dir]` | Collections: tarball + `catalog.json` in `.apkg-out/`. EEs: local image (tagged `localhost/ee/<name>:<tag>`, or under `--registry`) + `catalog.json`. |
| `apkg publish [--path DIR] [--registry R] [--tag TAG] [--dry-run] [--insecure] [...build flags]` | Runs `build`, then pushes with portal annotations. EEs also get the catalog attached. Removes `.apkg-out/` afterwards unless `--keep-build-dir`. `--dry-run` builds and shows what would be pushed. |
| `apkg index [--path DIR] [--tag TAG] --platform P[,P...] [--registry R] [--dry-run]` | Joins EE images already published per platform (`publish --platform P --no-index`) into one image index under `TAG`. See [Multi-architecture EEs](#multi-architecture-ees). |
| `apkg inspect <image \| tarball> [--pull]` | Prints `catalog.json` for a local EE image or a collection `.tar.gz`. |
| `apkg install [TARGET...] [-r FILE] [-e DIR] [--venv DIR] [--python V] [--ansible-core SPEC] [--with PKG] [--seed] [-p DIR] [--wheel-dir DIR] [-s SERVER] [--no-deps] [--force] [--dry-run]` | Installs collections from Galaxy, Automation Hub or the registry, and EEs. See [Installing](#installing). |
| `apkg list [--venv DIR \| -p DIR]` | Lists installed collections: version, how they got there (wheel, editable, unmanaged, link), and copies elsewhere that shadow them. See [Managing installed collections](#managing-installed-collections). |
| `apkg tree [NS.NAME...] [--venv DIR \| -p DIR]` | Installed collections with their collection dependencies; marks missing and out-of-range ones. |
| `apkg check [--venv DIR \| -p DIR] [--no-python]` | Checks collection dependencies, `requires_ansible` against the installed ansible-core, and Python requirements (`pip check`). Exits non-zero on a problem. |
| `apkg uninstall NS.NAME... [--venv DIR \| -p DIR] [--force] [--dry-run]` | Removes collections; refuses while other installed collections need them, unless `--force`. |
| `apkg self-update [--check] [--version V] [--force]` | Replaces this binary with the newest (or given) GitHub release, after checking its `.sha256` and running it once. |
| `apkg doctor [--registry R] [--toolchain-image IMG] [--platform P]` | Checks podman, rootless/subuid setup, toolchain image, host tools, QEMU emulation for non-native platforms, registry credentials and reachability. Exits non-zero on a failure. |

`build` and `publish` take `--platform os/arch[/variant]` (repeatable or
comma-separated) for EEs; `publish` also takes `--no-index`.

Global flags: `--json` prints results as JSON on stdout; `-v`/`-vv` raise log
detail on stderr (`RUST_LOG` also works). Progress and tool output go to
stderr, so stdout stays machine-readable.

### Output

apkg shows one line per step instead of the raw output of
`ansible-builder`, `podman` and `ansible-galaxy`:

```text
✔ Generating build context  ansible-builder  6.1s
✔ Building quay.io/me/apkg-ee-test:0.1.0  2m 41s
✔ Inspecting contents  ansible-core 2.18.20 · 3 collections · 37 Python packages · 164 system packages  4.3s
✔ Pushing quay.io/me/apkg-ee-test:0.1.0  sha256:3f1c9a0b2d4e · catalog attached  18.2s
✔ ee published: quay.io/me/apkg-ee-test:0.1.0
```

- **In a terminal**, the running step has a spinner, a timer and the tool's
  latest output line (`STEP 7/14: RUN …`).
- **When piped or in CI**, each step prints a line when it starts and when
  it ends.
- **`-v`** streams the tools' full output under each step heading.
- **On failure**, apkg prints the failing step's last 25 output lines and
  saves everything to `.apkg-out/apkg.log`.

Colors follow `NO_COLOR` and `CLICOLOR`/`CLICOLOR_FORCE`.

## Installing

`apkg install` installs collections from your registry (what `apkg publish`
pushed) and from Galaxy or Automation Hub, using the servers and tokens in
your `ansible.cfg`.

```sh
# From Galaxy (or your ansible.cfg servers), with dependencies
apkg install ansible.netcommon --venv .venv

# One server only, by ansible.cfg name or URL
apkg install cisco.ios -s automation_hub

# Into a virtualenv (created if missing): cisco.ios, the collections it
# depends on, and all their Python requirements, in one uv/pip install
apkg install cisco.ios --venv .venv --registry quay.io/me

# With no -p, --wheel-dir or --venv: $VIRTUAL_ENV, else ./.venv if it exists
apkg install cisco.ios

# Unpack into ./collections/ansible_collections/cisco/ios (like ansible-galaxy -p)
apkg install cisco.ios -p ./collections

# Specific version or a range
apkg install 'cisco.ios:11.7.1' 'ansible.utils:>=6,<7' -p ./collections

# A wheel per collection, for your own uv/pip install
apkg install cisco.ios --wheel-dir ./wheels
uv pip install ./wheels/*.whl

# Everything in a requirements.yml (the ansible-galaxy format)
apkg install -r requirements.yml

# Your own checkout, editable: linked, not copied, so edits apply at once;
# its dependencies come from your sources. With no venv active, ./.venv is
# created. [test] adds test-requirements.txt.
apkg install -e '.[test]'

# A dev environment like ade's: Python 3.12, ansible-core devel,
# ansible-dev-tools, all resolved in one uv call
apkg install -e . --python 3.12 --ansible-core devel --seed

# Your checkout copied like a release (git-tracked files)
apkg install . --venv .venv

# Full references need no configured registry; EEs go to podman pull
apkg install quay.io/me/collections/cisco/ios:11.7.1 -p ./collections
apkg install ee:apkg-ee-test:0.1.0
```

| Target | Meaning |
|---|---|
| `ns.name` | Newest non-prerelease version |
| `ns.name:1.2.0` or `ns.name==1.2.0` | That version |
| `ns.name:>=1.0,<2` | Highest version in the range |
| `ee:name[:tag]` | EE image, pulled with podman |
| `host/repo[:tag\|@digest]` | Any reference; apkg checks whether it is a collection or an image |
| `-r requirements.yml` | Every entry under `collections:` (name, `version`, `source`, `type: galaxy\|oci\|file\|url`); `roles:` are skipped with a warning |
| `-e DIR[extras]` | A local checkout with `galaxy.yml`, installed editable; `[test]` also installs `test-requirements.txt` |
| `.`, `./dir[extras]`, `/abs/dir` | A local checkout, copied (`git ls-files`); `type: dir` in requirements.yml |
| `path/ns-name-1.0.0.tar.gz`, `https://.../x.tar.gz` | A collection tarball (`type: file\|url` in requirements.yml) |

- Downloads are verified against their digest and cached in
  `~/.cache/apkg` (`APKG_CACHE_DIR` to move it).
- An install of the same version is left alone; `--force` reinstalls. A
  directory that is not an installed collection (a source checkout) is never
  overwritten without `--force`.
- A wheel installs the collection to `site-packages/ansible_collections/`
  and lists its Python requirements and `ansible-core` range as
  dependencies. Collection names never become Python dependencies, so pip or
  uv can't fetch a collection from PyPI by mistake.
- Collection dependencies (`dependencies` in `MANIFEST.json`) are resolved
  by apkg against the registry's tags and installed too: the highest
  version that satisfies every collection asking for it. If two collections
  want versions nothing satisfies, apkg stops and names both; pick one on the
  command line (`ansible.utils:6.0.0`). `--no-deps` installs only what you
  named and lists what it skipped. Never from PyPI.
- **Sources.** By default the registry is asked first, then the
  `ansible.cfg` Galaxy servers in order; the first that has a collection
  decides its version. `[[source]]` in `apkg.toml` sets the list and can pin
  namespaces to one source (`namespaces = ["acme"]`), so private
  collections never come from a public server. See
  [docs/install.md](docs/install.md#sources-srcinstallsourcers-srcgalaxyrs).
- `--venv` hands every wheel to one `uv pip install` (or the venv's pip
  when uv is not installed), so the Python requirements of all collections
  are resolved together. Design: [docs/install.md](docs/install.md).
- **Environment.** ansible-core goes into the venv too: the newest the
  collections allow, or `--ansible-core` (`2.19.4`, `2.19` for the newest
  patch, `'>=2.17'`, a branch or tag such as `devel` or `stable-2.18`, a
  URL, or `none`). `--with PKG` (repeatable) and `--seed`
  (ansible-dev-tools) join the same resolution. A new venv uses `--python`
  (a version uv downloads if needed, or an interpreter) and
  `--system-site-packages`; an existing one must match `--python`.
  `--installer uv|pip` overrides the choice.
- **System packages.** Collections' `bindep.txt` (or `dependencies.system`
  in `meta/execution-environment.yml`) is checked with `uv tool run bindep`
  after installing; missing packages are a warning.
  `--no-system-check` skips it.
- **Isolation.** ansible-core searches its collections path
  (`~/.ansible/collections`, `/usr/share/ansible/collections`, or whatever
  `ANSIBLE_COLLECTIONS_PATH` / `ansible.cfg` say) *before* a virtualenv,
  so an old copy there silently wins. After installing, apkg names every
  installed collection hidden that way. `--isolation` (ade's
  `--isolation-mode` / `--im` also work; `APKG_ISOLATION` sets a default):

  | Mode | Behaviour |
  |---|---|
  | `warn` (default) | Install, then report shadowed collections. |
  | `cfg` | Set `collections_path = .` (or the `-p` directory) in `./ansible.cfg`, so only this workspace's collections count. A new `./ansible.cfg` starts as a copy of the config file in effect (`~/.ansible.cfg`), since ansible-core reads only one. `~/.ansible.cfg` itself is never edited. |
  | `restrictive` | Refuse to install while any collection is on ansible-core's collections path. |
  | `none` | No checks. |

  `apkg doctor` reports collections on that path too.

## Managing installed collections

```sh
apkg list                      # $VIRTUAL_ENV, else ./.venv; or --venv DIR / -p DIR
apkg tree                      # dependency tree from the collections nothing else needs
apkg check                     # exit 1 if a requirement is not met
apkg uninstall cisco.ios       # refuses while another collection needs it
```

- `list` and `tree` read the virtualenv from disk: collection wheels (from
  apkg or any wheel installer), editable installs, and collections
  `ansible-galaxy` (or ade) put in `site-packages/ansible_collections`
  ("unmanaged").
- `check` tests every collection dependency against the installed
  version, and each `requires_ansible` against the venv's ansible-core.
  A collection shadowed by a copy elsewhere on ansible-core's path is
  checked at the version ansible-core will actually load. Then it runs
  `uv pip check` (or `pip check`) for the Python packages.
- `uninstall` removes wheels through uv/pip, so pip's records stay
  right; their Python requirements stay installed, as with pip.
  Unmanaged collections and `-p` directories are deleted; for an
  editable install or a `-p` link, the checkout is left alone.

## Running as `ade`

apkg also runs ansible-dev-environment's command line, so tox-ansible, the
VS Code extension and ade scripts work unchanged: same options, defaults
(`--seed`, `--im cfg`), `--version` and exit codes (0, 1, 2 for warnings).

```sh
apkg ade install -e --venv .venv --acv 2.19 .
ln -s "$(command -v apkg)" ~/.local/bin/ade     # then plain `ade ...`
```

See [docs/ade.md](docs/ade.md) for the full mapping.

## Toolchain runtime

| `--runtime` | Behaviour |
|---|---|
| `auto` (default) | Host `PATH` if the needed tool exists (for CI already running in `apkg-toolchain`), otherwise the container. |
| `container` | Always `podman run --rm` the toolchain image. |
| `host` | Always the host `PATH`; fails if the tool is missing. |

In container mode the project is mounted at `/workspace` (with `:Z` on
SELinux-enforcing hosts), `--userns=keep-id` is added on rootless Linux so
outputs are owned by you, and any `ANSIBLE_GALAXY_SERVER_*` variables are
passed through by name (values never appear on the command line).

The image defaults to `ghcr.io/cidrblock/apkg-toolchain:<apkg version>`.
Override with `--toolchain-image`, `APKG_TOOLCHAIN_IMAGE`, or `apkg.toml`.
Build it yourself from [`Containerfile.toolchain`](Containerfile.toolchain).

## Registry layout

| Artifact | Default reference |
|---|---|
| EE | `<registry>/ee/<name>:<tag>` |
| EE catalog | referrer of the EE manifest (untagged) |
| Collection | `<registry>/collections/<namespace>/<name>:<version>` |

`<registry>` may include a path prefix (`registry.internal/platform`). Tags
are made OCI-safe (`1.0.0+build` → `1.0.0_build`). Both templates are
configurable.

## Configuration: `apkg.toml`

Optional, in the project directory. Precedence: CLI flag › environment
(`APKG_REGISTRY`, `APKG_RUNTIME`, `APKG_TOOLCHAIN_IMAGE`) › `apkg.toml` ›
default. Unknown keys are rejected. Every key below shows its default.

```toml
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

## What gets published

**Collections**: an OCI image manifest with `artifactType`
`application/vnd.ansible.collection`; config blob = the tarball's
`MANIFEST.json`; layer 0 = the tarball; layer 1 = README (optional).
Annotations: `org.opencontainers.image.{title,version,description,authors,licenses,url,source,documentation,created,revision}`
plus `io.ansible.collection.{namespace,name,tags,dependencies,issues}`.

**EEs**: the image is built with OCI annotations and labels
(`title`, `version`, `description`, `authors`, `created`, `revision`) and
pushed in OCI format. After an introspection pass the catalog is attached
per `[ee] catalog`:

- *annotations*: the image manifest is re-pushed with
  `io.ansible.ee.{ansible-core.version,python.version,os,collections,collections.count,catalog.schema-version}`
  (`collections` is `ns.name:version,...`, truncated at a whole entry with
  `collections.truncated=true` when over the limit).
- *referrer*: `catalog.json` is pushed as an artifact whose `subject` is the
  image manifest. On registries without the referrers API, apkg maintains
  the OCI tag-schema fallback index (`sha256-<digest>`).

The catalog schema (`schema_version` 1.0) lists OS release, Python version
and packages, `ansible-core` version, installed collections, and system
packages (rpm, dpkg or apk). See [docs/design.md](docs/design.md).

## Multi-architecture EEs

With platforms (`--platform linux/amd64,linux/arm64` or `[ee] platforms`),
apkg generates the build context once, then for each platform:

1. `podman build --platform <p>` tagged `<tag>-<arch>` (`1.0-amd64`,
   `1.0-arm64`, `1.0-arm-v7`);
2. introspects that image under its own architecture into
   `.apkg-out/catalog-<arch>.json` (the catalog records `platform`);
3. on publish, pushes `<tag>-<arch>` and attaches its catalog (summary
   annotations and/or referrer), exactly like a native EE.

It then pushes an OCI image index under `<tag>`. Clients such as Podman pick
their architecture from it. The index carries the build annotations,
`io.ansible.ee.platforms` (`linux/amd64,linux/arm64`) and the catalog
summary of the first platform; its catalog referrer has one
`catalog-<arch>.json` layer per platform, each annotated with
`io.ansible.ee.platform`. The per-platform tags stay in the registry.

Non-native platforms are emulated, which needs QEMU binfmt handlers on Linux
(`qemu-user-static`, or `docker/setup-qemu-action` in GitHub Actions);
`apkg doctor --platform ...` checks for them. Podman machine on macOS
emulates on its own. Emulated builds are slow when pip compiles wheels.

**Native runners instead of emulation.** Build each platform where it is
native and join them afterwards:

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

`apkg index` reads each `<tag>-<arch>` image, checks its config really is
that platform, reads its catalog back from the referrer, and pushes the
index with the same annotations and catalog as a single-host build.

## Registry credentials

Read from Podman/Docker auth files, in Podman's order:
`$REGISTRY_AUTH_FILE`, `$XDG_RUNTIME_DIR/containers/auth.json`,
`~/.config/containers/auth.json`, `$DOCKER_CONFIG/config.json` /
`~/.docker/config.json`. Inline `auth`, `username`/`password`,
`identitytoken` and Docker credential helpers are supported. Log in with
`podman login` as usual.

## CI example (GitHub Actions)

```yaml
- run: podman login -u "$USER" -p "$TOKEN" registry.internal
- run: apkg publish --registry registry.internal/platform --json > publish.json
```

## Development

```sh
scripts/dev/check.sh                         # fmt, clippy -D warnings, tests
zot serve scripts/dev/zot.json &             # local registry on :5000
APKG_TEST_REGISTRY=127.0.0.1:5000 cargo test --test registry
```

Unit tests need nothing external. `tests/cli.rs` drives the binary with a
stand-in `ansible-galaxy`. CI additionally runs the registry tests against
`distribution/registry` (fallback referrers) and zot (native referrers), and
builds the toolchain image to publish a real collection and EE end to end.

Releases: push a `vX.Y.Z` tag matching `Cargo.toml`; Actions builds the
binaries, publishes `ghcr.io/cidrblock/apkg-toolchain:X.Y.Z`, and creates the
GitHub release.

## License

[MIT](LICENSE)
