---
title: "Install design"
description: "How apkg install resolves, fetches, verifies and installs collections."
---

Revised from the original design doc (Dec 2026). This file is the current
plan; the guides on this site document what ships.

## Goal

Install collections and EEs published by `apkg publish` straight from an
OCI registry, and give pip/uv everything they need to install a
collection's Python dependencies in the same environment.

## The main change from the original design

The original design put collection-to-collection dependencies into wheel
`Requires-Dist` (`ansible-collection-ansible-utils>=2.0`) and let uv/pip
resolve the whole graph from a `--find-links` directory.

**Revised:** apkg resolves collection versions itself, against registry
tags, and installs each collection wheel **by file path**. Wheel
`Requires-Dist` carries only real Python packages (plus `ansible-core` from
`requires_ansible`).

Why:

- **Dependency confusion.** A `Requires-Dist` on
  `ansible-collection-<ns>-<name>` makes uv/pip look that name up on every
  configured index, including PyPI. Anyone can register it there with a
  higher version. Installing by path, with no collection names in the
  metadata, means a collection never comes from a Python index.
- **Collection versions are SemVer, not PEP 440.** Ranges in
  `MANIFEST.json` (`>=2.0.0,<3`, `*`, `!=`) are resolved with SemVer rules,
  which is what ansible-galaxy does; converting them to PEP 440 specifiers
  changes prerelease behaviour.
- **Errors.** "no version of ansible.utils matches >=9 in
  registry/collections/ansible/utils; newest: 6.1.1" is clearer than a
  resolver conflict about synthesized package names.

uv/pip still resolve every Python requirement of every collection in one
pass, which was the point of the wheel approach.

## Targets

| Form | Meaning |
|---|---|
| `ns.name` | Newest non-prerelease version in the configured registry |
| `ns.name:1.2.0`, `ns.name==1.2.0` | Exactly that version |
| `ns.name:>=1.0,<2` | Highest tag matching the SemVer range (`!=` not yet) |
| `ee:name[:tag]` | EE in the configured registry, via `podman pull` |
| `host/repo[:tag\|@digest]` | Full reference; the manifest says whether it is a collection (has the collection tarball layer) or an image |

Tags are read as versions with `_` mapped back to `+` (publish writes
`1.0.0+build` as `1.0.0_build`).

## Pipeline per collection

1. Resolve the tag (tag list only for ranges), pull the manifest. A pinned
   `@sha256:` manifest is checked against its digest.
2. Fetch the tarball layer into `~/.cache/apkg/blobs/sha256/<hex>`
   (`$APKG_CACHE_DIR`, `$XDG_CACHE_HOME/apkg`). Content is hashed on write
   and on every read; a corrupt entry is discarded and fetched again.
3. Read the archive in memory. Every path is normalized; absolute paths and
   `..` are refused. Symlinks to files inside the archive become copies;
   other links are skipped with a warning.
4. Then, depending on flags:
   - `-p DIR`: unpack to `DIR/ansible_collections/<ns>/<name>/` via a
     staging directory and rename, so a failure never leaves a half-written
     tree. Same version present: nothing to do (`--force` to redo). A
     directory without `MANIFEST.json` (a source checkout) is not
     overwritten without `--force`.
   - `--wheel-dir DIR`: write a wheel (below), cached under
     `~/.cache/apkg/wheels/<blob-hex>/`.
     A cached wheel is rewritten only when its bytes change (wheels are
     deterministic: fixed zip timestamps and order), because uv caches a
     local wheel by path and modification time. A repeat install of the same
     collections is then a full uv cache hit: nothing downloaded, nothing
     unpacked; only the Galaxy metadata lookups touch the network.
   - `--venv DIR`: build the wheels the same way, then install all of them
     in one `uv pip install --python DIR/bin/python <wheel paths>`
     (`python -m pip install` when uv is not on `PATH`). The venv is created
     if it was named with `--venv` and does not exist. With no destination
     flag, `$VIRTUAL_ENV`, else `./.venv` if it exists. `--force` adds
     `--reinstall-package` per collection (pip: `--force-reinstall`).

## Wheel

- Name `ansible-collection-<ns>-<name>`, file
  `ansible_collection_<ns>_<name>-<pep440>-py3-none-any.whl`.
- Contents at `ansible_collections/<ns>/<name>/`, where ansible-core looks
  in `site-packages`.
- Version: SemVer to PEP 440 (`1.0.0-beta.2` → `1.0.0b2`, `-rc1` → `rc1`,
  `-dev.3` → `.dev3`, build metadata → local version). A prerelease label
  with no PEP 440 meaning is an error, not a silent reorder.
- `Requires-Dist`: `ansible-core<requires_ansible>` from `meta/runtime.yml`,
  then the Python requirements, first source found:
  `meta/execution-environment.yml` `dependencies.python` (file or inline
  list), `requirements.txt`, `pyproject.toml` `[project] dependencies`.
  Comments and continuations are handled, `-r` includes are followed inside
  the archive, pip options, bare URLs and paths are dropped with a warning.
- `RECORD` with sha256 of every file, deterministic zip (fixed timestamps,
  sorted entries), `apkg.json` in the dist-info recording the source
  reference and manifest digest.

## Milestones

| # | Scope | State |
|---|---|---|
| 1 | Pull and unpack (`-p`), EE pull, version ranges, cache | Done |
| 2 | Wheel synthesis (`--wheel-dir`) | Done |
| 3 | Transitive collection resolution from `MANIFEST.json` dependencies (`--no-deps` to skip); install into a venv (`--venv`, `$VIRTUAL_ENV`, `.venv`): all collection wheels by path in one `uv pip install` (pip fallback) | Done |
| 4 | `-r requirements.yml`; editable local installs (`-e ./path`) | Done |
| 5 | Galaxy / Automation Hub sources (native v3 client, `ansible.cfg` servers and tokens), `[[source]]` list with namespace pins, `--server`, `source:` in requirements.yml, tarball files and URLs | Done |
| 6 | Environment: `--python`, `--ansible-core`, `--with`, `--seed`, `--system-site-packages`, `--installer`; extras (`.[test]`); copied local checkouts (`./dir`, `type: dir`); default `./.venv` for checkouts; bindep check | Done |
| 7 | Isolation: shadowed-collection report, `--isolation warn\|cfg\|restrictive\|none`, `apkg doctor` check | Done |
| 8 | Management: `apkg list`, `tree`, `check`, `uninstall` over an inventory read from disk | Done |

Not planned unless asked: `--system` installs. Signature checking
(`signatures:`) comes after the ade milestones.

## Dependency resolution (`src/install/resolve.rs`)

- Breadth-first over `MANIFEST.json` `dependencies`. Collections named on
  the command line are resolved first, so a version given there wins.
- Each collection gets the highest registry tag matching the first range
  seen; prereleases only when a range names one. It is pulled once.
- A later range the chosen version does not satisfy is an error naming the
  chosen version, why it was chosen, and the new requirer. No backtracking:
  collection graphs are shallow and ansible-galaxy does not backtrack
  either. The fix is a version on the command line.
- `*`, `>=1.0.0,<2.0.0` and bare versions (exact) parse as in
  ansible-galaxy; `!=` is not supported yet.
- Lookups go through the source list (next section). A missing dependency
  is an error naming who needs it and what each source said. Never PyPI.

## Sources (`src/install/source.rs`, `src/galaxy.rs`)

An ordered list of OCI registries and Galaxy servers.

- **Default** (no `[[source]]` in `apkg.toml`): the configured registry
  (`--registry`, `APKG_REGISTRY`, `[registry] url`), then every Galaxy
  server ansible-galaxy would use. With no registry, dependencies of a full
  reference `host/prefix/collections/ns/name:tag` are looked up under the
  same `host/prefix` first.
- **`ansible.cfg`** is found and read as ansible-core does
  (`$ANSIBLE_CONFIG`, `./ansible.cfg`, `~/.ansible.cfg`,
  `/etc/ansible/ansible.cfg`): `[galaxy] server_list` and
  `[galaxy_server.NAME]` (`url`, `token`, `auth_url`, `client_id`,
  `client_secret`, `username`, `password`, `validate_certs`, `timeout`), the
  `ANSIBLE_GALAXY_SERVER_<NAME>_<KEY>` overrides, `[galaxy] server`,
  `ignore_certs`, `server_timeout`, and the token file (`token_path`,
  default `~/.ansible/galaxy_token`) for the default server. Auth is chosen
  in ansible-galaxy's order: username (Basic), `auth_url` (exchange the
  offline token, Automation Hub), token (`Token`).
- **`[[source]]`** replaces the default list:

  ```toml
  [[source]]                 # private collections: only from here
  type = "registry"
  url = "registry.internal/platform"
  namespaces = ["acme"]

  [[source]]
  type = "galaxy"
  name = "hub"
  url = "https://hub.internal/api/galaxy/"
  token_env = "HUB_TOKEN"    # never the token itself

  [[source]]
  type = "ansible-cfg"       # the ansible.cfg servers, in their order
  ```

- **Choosing a source.** A namespace pinned by any source is looked up only
  in the sources pinning it. Otherwise the unpinned sources are tried in
  order, and **the first that has the collection at all decides its
  version**; later sources are never asked for a higher one.
  ansible-galaxy instead takes the highest version across all servers,
  which lets a public server shadow a private collection. A source that
  answers 404 or an empty list counts as "not there"; a registry that
  denies access (quay.io does for repositories that do not exist) too,
  and the reason appears if nothing has it. Network and authentication
  errors on a Galaxy server stop the install.
- **`--server NAME|URL`** (`-s`, as ansible-galaxy) uses that one source for
  everything; an unknown URL is a Galaxy server with the token file's
  token. `source:` on a requirements.yml entry does the same for that entry
  only (its dependencies use the list).
- **Galaxy downloads** are checked against the sha256 the API publishes,
  cached by it like registry blobs, and the tarball's own version must
  match. Tarball files and URLs (`type: file|url`, or a `*.tar.gz` /
  `https://` target) have no published digest; the report shows a warning
  for URLs.

## `requirements.yml` (`src/install/requirements.rs`)

The ansible-galaxy format, so one file serves both tools:

- `collections:` entries are a name, or a mapping with `name`, optional
  `version` (range, exact, `==x.y.z` or `*`), `source` (a source name or
  URL) and `type`: absent, `galaxy` or `oci` (looked up in the sources),
  `file` or `url` (a tarball), `dir` (a local checkout, copied). `name` may
  be a full OCI reference (then no `version`).
- `signatures` is ignored with a warning. `roles:` are skipped with a
  warning.
- Types `git` and `subdirs`, unknown keys and a roles-only (top-level list)
  file are errors.
- EEs are not accepted: ansible-galaxy rejects any top-level key besides
  `collections` and `roles`, and any other `type`, so adding them would
  break the file for ansible-galaxy. Install EEs as targets
  (`ee:name:tag`).
- `-r` repeats and mixes with targets and `-e`; everything is resolved
  together.

## Environment (`src/install/core.rs`, `venv.rs`, `system.rs`)

What ade sets up around the collections, in the same single install:

- **ansible-core** is always a requirement of the venv install: bare
  `ansible-core` (the newest the collections' `requires_ansible` allow, or
  what is already installed), or `--ansible-core`: `2.19.4` → `==2.19.4`,
  `2.19` → `==2.19.*`, a specifier as given, a branch or tag →
  `ansible-core @ https://github.com/ansible/ansible/archive/<ref>.tar.gz`
  (as ade does), a URL → `ansible-core @ <url>`, `none` → nothing. A
  conflict with a collection's `requires_ansible` is uv's resolver error.
- **`--with`** requirements (and `--seed` = `ansible-dev-tools`) are added
  to the same call; values starting with `-` are refused so they cannot
  become installer options.
- **New venvs:** `--python` goes to `uv venv --python` (a version uv
  downloads if needed, or an interpreter); with pip, `3.12` means
  `python3.12`. `--system-site-packages` is passed through. An existing venv
  is used as is, except that a `--python` version must match its
  `pyvenv.cfg`.
- **Default venv:** with no destination flag and no `$VIRTUAL_ENV`,
  `./.venv` is used if it exists and created when a target is a local
  checkout (`-e`, `./dir`), as ade does. Registry and Galaxy targets
  still need a destination.
- **Extras** (`DIR[test,lint]`, local checkouts only): ade's lookup,
  `<extra>-requirements.txt`, then `requirements-<extra>.txt`, plus
  `[project.optional-dependencies]` in `pyproject.toml`. They become plain
  `Requires-Dist` of that collection's wheel (checkouts are always
  reinstalled, so nothing goes stale). A missing extra is an error.
- **Copied checkouts** (`apkg install ./dir`): the files `git ls-files
  --cached --others --exclude-standard` lists (tracked plus new, minus
  ignored), or outside git every file except `.git`, `__pycache__`, `.tox`,
  `.venv`, `.mypy_cache` and `*.pyc`. Then the normal wheel path. Like
  tarballs, they are reinstalled on every run, since the content can change
  without a version bump.
- **System packages:** each collection's `dependencies.system` from
  `meta/execution-environment.yml` (file or inline list), else
  `bindep.txt`, merged and checked with `uv tool run bindep -b`. Missing
  packages are a warning naming the collections; apkg never installs system
  packages. Without uv the check is skipped with a note.
- The report shows the ansible-core version in the venv afterwards.

## Isolation (`src/isolation.rs`)

ansible-core's collection finder searches the configured collections path
first and `sys.path` (the venv) after it, and the first copy of a
collection wins. apkg resolves that path as ansible-core does:
`ANSIBLE_COLLECTIONS_PATH` (then the pre-2.19 `..._PATHS`), else
`[defaults] collections_path` (then `collections_paths`) in the config file
in effect, else `$ANSIBLE_HOME/collections:/usr/share/ansible/collections`;
`~` and `$VAR` expanded, relative entries against the cwd (environment) or
the config file's directory, a trailing `ansible_collections` stripped.
`collections_scan_sys_path = false` means no venv is searched at all.

- **Shadows:** an installed collection (this run's, plus everything already
  in the venv's `site-packages/ansible_collections`) that also sits in a
  configured directory. For `-p DIR` only directories before `DIR` count,
  and `DIR` missing from the path is its own warning.
- **`cfg`** runs before installing. It refuses when `./ansible.cfg` would
  not be read (`ANSIBLE_CONFIG` names another file, `ANSIBLE_COLLECTIONS_PATH`
  is set, the directory is world-writable) and edits the file line by
  line, keeping comments. ade edits `~/.ansible.cfg` when there is no
  `./ansible.cfg`; apkg instead creates `./ansible.cfg` from a copy of the
  file in effect, so Galaxy servers keep working and other workspaces are
  untouched.
- **`restrictive`** runs before installing and fails on any collection in
  a configured directory (other than the `-p` destination), like ade.
- A copied checkout (`./dir`) now gets a `MANIFEST.json` written from
  `galaxy.yml`, so it is recognised as an installed collection.

## Editable installs (`src/install/local.rs`)

`apkg install -e DIR[extras]` takes a checkout with `galaxy.yml`
(namespace, name and version are required). Nothing is copied.

- **`--venv`:** an editable wheel with no collection files, only
  `<dist>.pth`. Its one line is a directory that holds
  `ansible_collections/<ns>/<name>` leading to the checkout: the directory
  above the checkout's `ansible_collections/` when it already sits at
  `.../ansible_collections/<ns>/<name>`, otherwise
  `<venv>/apkg-editable/<ns>.<name>/`, where apkg makes that path a
  symlink. ansible-core scans `sys.path` for collections, so modules,
  plugins and `ansible-doc` see edits immediately.
- The wheel declares the checkout's Python requirements and
  `requires_ansible` like any other, and is installed in the same uv/pip
  call, by path.
- Its version is `<version>+editable` (PEP 440 local label). Switching
  between an editable and a registry install of the same release is a
  version change to uv/pip, so neither is skipped as "already satisfied".
  Editable dists are always reinstalled, since the checkout may have moved.
- **`-p DIR`:** `DIR/ansible_collections/<ns>/<name>` becomes a symlink to
  the checkout. An existing link is repointed; a real directory is replaced
  only with `--force`.
- `--wheel-dir` alone is an error for `-e` (a wheel of live sources is
  meaningless); with other destinations it is skipped with a warning.
- The checkout's `galaxy.yml` `dependencies` are resolved from the registry
  like any other root (`--no-deps` skips them). It satisfies other
  collections' dependencies on it.
- Symlinks: Linux and macOS only, like apkg's release binaries.
- Known gap: `ansible-galaxy collection list` reads only its collection
  paths and `site-packages`, so it does not list editable collections;
  ansible-core itself loads them.

## Managing what is installed (`src/inventory.rs`, `src/manage.rs`)

`Inventory::scan` reads a virtualenv or `-p` directory from disk, with no
Python process:

- **Wheel**: an `ansible_collection_*` dist-info; the collection is the
  directory its `RECORD` lists under `ansible_collections/`.
- **Editable**: a dist-info whose `RECORD` holds one top-level `.pth`; the
  collection is the one under that path whose distribution name matches.
- **Unmanaged**: `site-packages/ansible_collections/<ns>/<name>` that no
  dist-info claims (ansible-galaxy, ade).
- **Directory / Link** under `-p`.

Versions and dependencies come from `MANIFEST.json` (else `galaxy.yml`),
`requires_ansible` from `meta/runtime.yml`, ansible-core's version from its
dist-info. The install's isolation report uses the same inventory, so
editable collections are checked for shadowing too.

`check` compares collection ranges with SemVer ordering (pre-releases
count when they fit, `*` matches anything) and `requires_ansible` with a
small PEP 440 subset (`src/inventory/pep440.rs`: `>= <= > < == != ~=`,
`.*` wildcards). A dependency shadowed by a copy earlier on ansible-core's
path is checked at the shadowing version, since that is the one loaded.
`uninstall` refuses a collection others still depend on unless `--force`
(or they go in the same run), and then lists what it left broken.
