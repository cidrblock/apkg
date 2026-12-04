# `apkg install` — design

Revised from the original design doc (Dec 2026). This file is the current
plan; README.md documents what ships.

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
| 3 | Transitive collection resolution from `MANIFEST.json` dependencies; install into a venv (`--venv`, `$VIRTUAL_ENV`, `.venv`): all collection wheels by path in one `uv pip install` (pip fallback) | Next |
| 4 | `-r requirements.yml`; editable local installs (`-e ./path`, a `.pth` pointing at a generated `ansible_collections` tree) | Later |

Not planned unless asked: `--galaxy-fallback` to Galaxy/Automation Hub for
dependencies missing from the registry (adds a second trust source and its
API); `--system` installs.

Milestone 3 resolution: breadth-first over `dependencies`, highest version
satisfying every range seen so far; a conflict is an error naming both
requirers. No backtracking; collection graphs are shallow and
ansible-galaxy does not backtrack either.
