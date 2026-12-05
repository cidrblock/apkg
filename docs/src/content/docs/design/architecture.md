---
title: "Architecture and decisions"
description: "How apkg is built, and every decision that refines the original design document."
---

Implements the "apkg — Unified Ansible Execution Environment & Collection
OCI Packager" design document (2026-12-04). This page records the
architecture as built and every decision that differs from or refines it.

## Architecture

```text
src/
├── main.rs           thin binary: parse, init tracing, run
├── lib.rs            modules are public for integration tests
├── cli.rs            clap definitions; cli/dispatch.rs runs subcommands
├── config.rs         apkg.toml, env/flag precedence, registry + templates
├── content.rs        content types: descriptor table, Content trait, flag checks
│   ├── ee.rs         execution environments
│   └── collection.rs collections
├── detect.rs         table-driven project detection, YAML validation
├── workspace.rs      project root, .apkg-out, shared annotations, tag rules
├── runner.rs         CommandSpec, host-vs-container toolchain, HostFacts
├── ui.rs             step progress (spinner / plain / -v), failure log
├── collection.rs     tarball reading, annotations, artifact assembly
│   ├── stage.rs      copy source without .apkg-out/.git before building
│   └── pipeline.rs   build + publish
├── ee.rs             pure command/artifact construction for EEs
│   ├── pipeline.rs   create → podman build (per platform) → introspect
│   ├── publish.rs    push → annotate → referrer, then the image index
│   └── index.rs      `apkg index`: join per-platform images from the registry
├── platform.rs       os/arch[/variant] parsing, normalization, tag suffixes
├── catalog.rs        catalog.json schema, sentinel parsing, summary annotations
├── auth.rs           Podman/Docker auth files and credential helpers
├── oci.rs            manifests, digests, referrer fallback index (pure)
│   └── client.rs     network calls via oci-client
├── install.rs        `apkg install` (see design/install)
├── isolation.rs      ansible-core's collections path, shadow checks
├── inventory.rs      what is installed in a venv / -p dir, read from disk
├── manage.rs         list, tree, check, uninstall over the inventory
├── ade.rs            ade's command line (/apkg/ade/command-line/), translated to apkg's
├── doctor.rs         preflight checks
└── report.rs         human and JSON result output
scripts/introspect.py embedded with include_str!
packaging/wheel.py    release binary → PyPI wheel ansible-apkg (stdlib only)
```

Rule of thumb: every module builds commands and manifests as plain values
(`CommandSpec`, `Artifact`) that unit tests compare exactly; a small
`pipeline`/`client` layer executes them. This keeps >90% of the logic
testable without Podman or a registry.

## Decisions

| # | Decision | Why |
|---|---|---|
| 1 | `oci-client` instead of `oci-distribution` | `oci-distribution` is deprecated; `oci-client` is its renamed successor (same maintainers). |
| 2 | rustls with the *ring* provider, no OpenSSL | Static musl and macOS builds without system libraries or cmake. ring is deprecated in rustls 0.23.48 for lacking post-quantum KX; acceptable for registry traffic, revisit with aws-lc-rs. |
| 3 | apkg serializes manifests and pushes raw bytes | The digest apkg reports is exactly the stored digest; annotation edits preserve unknown fields. |
| 4 | EE catalog attachment configurable: `both` (default), `referrer`, `annotations`, `none` | Design doc §8 leaves the portal's ingestion open. Annotations cap the collection list (8 KiB) because some registries limit manifest size; the referrer always has the full catalog. |
| 5 | Referrers tag-schema fallback | Registries without the referrers API (distribution v2) still expose the catalog via the `sha256-<digest>` index, per the OCI distribution spec. |
| 6 | EE images built and pushed with `--format oci` | Docker v2 manifests cannot carry annotations. |
| 7 | Annotations added after push (re-push of the manifest) | The catalog only exists after the image is built; re-pushing the manifest leaves config and layers untouched. The tag moves to the annotated manifest. |
| 8 | Introspection runs `--network=none --pull=never` with a world-readable temp script | It must not mutate or fetch anything; EEs run as a non-invoking uid. `inspect --pull` allows pulling. |
| 9 | Collection built from a staged copy (`.apkg-out/src`) | `ansible-galaxy` would otherwise pack `.apkg-out` (previous tarballs) into the new tarball. |
| 10 | Child process stdout goes to apkg's stderr | `--json` output on stdout stays parseable. |
| 11 | `ANSIBLE_GALAXY_SERVER_*` passed as `-e NAME` | Values never appear in `ps` or logs. |
| 12 | Default toolchain image `ghcr.io/cidrblock/apkg-toolchain:<apkg version>` | Binary and toolchain are released together from the same tag; no floating `latest` by default. |
| 13 | Toolchain image sets `HOME`, `ANSIBLE_HOME`, caches under `/tmp` | `--userns=keep-id` runs as the host uid whose home does not exist in the image. |
| 14 | EE without a registry is tagged `localhost/<ee_path>:<tag>` | Never collides with or shadows a remote image. |
| 15 | `publish` removes `.apkg-out` on success unless `--keep-build-dir`; `build` keeps outputs but removes intermediates (context, stage) unless `--keep-build-dir` | Design doc milestone 4. |
| 16 | Collection README pushed as a second layer (`text/markdown`) by default | Lets the portal render docs without unpacking the tarball; `include_readme = false` disables. |
| 17 | No crates.io publish in v1; GitHub release binaries | Bradley's decision 2026-12-04. |
| 18 | ~~Native host architecture only~~ Superseded by 20–25 (v0.2) | Design doc non-goal for v1. The toolchain image itself is multi-arch so arm64 hosts can use it. |
| 19 | Introspection re-executes itself under the interpreter named in the `ansible-galaxy`/`ansible` shebang when `python3` cannot import ansible | The design runs `--entrypoint python3`, but on RHEL 9 bases that is the OS Python 3.9 while ansible-core is installed for 3.11; without this the catalog misses ansible-core and its Python packages. |

| 20 | Multi-platform = one `podman build --platform` per platform, not `podman build --platform a,b --manifest` | Each platform image must be introspected and annotated on its own before the index exists; separate builds keep that explicit and let a failure name its platform. The build context is generated once. |
| 21 | Platform images pushed under `<tag>-<arch>` and kept | Every image needs a tag to push with `podman push`, the referrer fallback and `apkg index` find them by tag, and users can pull one architecture directly. The OS is in the suffix only when it is not Linux. |
| 22 | apkg writes the image index itself (JSON, not `oci-client` types) | Same rule as decision 3: the reported digest is what was stored. `oci-client` models architectures as a closed enum. |
| 23 | Index annotations carry the *first* platform's catalog summary plus `io.ansible.ee.platforms`; the index referrer carries every platform's catalog, one layer each | A portal reading only the tag sees an index. Collection and package versions rarely differ by architecture; per-platform truth stays on each platform manifest and in the per-layer catalogs. |
| 24 | `publish --no-index` + `apkg index` for native-runner CI | Emulated builds compile Python wheels under QEMU and are slow; matrix jobs on native runners avoid that. `apkg index` checks each image's config platform and reads catalogs back from referrers, so the result matches a single-host build. |
| 25 | Platform names normalized to Go `GOARCH` (`x86_64`→`amd64`, `aarch64`→`arm64`, `arm64/v8`→`arm64`) | Required by the OCI image spec for index entries; makes config-vs-request comparison exact. |
| 26 | Tool output is captured, not inherited: shown as one line per step, in full with `-v`, and saved to `.apkg-out/apkg.log` on failure | `podman build` of an EE prints thousands of lines; the user needs the step and the error. Child stdout/stderr are read line by line on threads; the latest line feeds the spinner and a 25-line tail is printed on failure. The mode (interactive, plain, verbose) is fixed at startup from `-v` and whether stderr is a terminal, so CI logs never contain spinner frames. `tracing` writes through the same layer so warnings don't tear the spinner. |
| 27 | `apkg install` resolves collection versions itself and installs wheels by path; wheel `Requires-Dist` holds Python packages and `ansible-core` only | A collection name as a Python requirement would be looked up on PyPI, where anyone can claim it (dependency confusion). Collection ranges are SemVer, resolved like ansible-galaxy. See [Install design](/apkg/design/install/). |
| 28 | Install downloads go through a content-addressed cache, hashed on write and on every read | A cache hit is as trustworthy as a fresh pull; a corrupt entry is refetched, not used. |
| 29 | Collection archives are read into memory with every path normalized; `..` and absolute paths are refused, in-archive file symlinks become copies | Prevents writes outside the destination; wheels cannot hold symlinks anyway. Collections are small enough to hold in memory. |
| 30 | Collection dependencies resolved breadth-first, highest match, no backtracking; conflicts are errors fixed from the command line | Matches ansible-galaxy's behaviour and keeps results predictable; collection graphs are shallow. The resolver is generic over a `Fetch` trait so it is unit-tested against an in-memory registry. |
| 31 | `--venv` installs every wheel in one `uv pip install` by path, falling back to the venv's pip | One resolver run sees all collections' Python requirements together; paths (not names) mean collections can only come from the verified wheels. |
| 32 | `-r` reads the ansible-galaxy requirements format only, no EE extension | ansible-galaxy rejects unknown top-level keys and types, so one file keeps working with both tools. |
| 33 | `-e` installs an editable wheel holding a `.pth` (venv) or a symlink (`-p`); version `+editable` | No copy, edits are live; the local label makes uv/pip replace a registry install of the same version and vice versa. |
| 34 | `self-update` picks the newest stable SemVer from the release list, not `/releases/latest` | All 0.x releases are marked GitHub "pre-release", which `/releases/latest` hides; SemVer pre-releases (`-rc.1`) are still skipped. |
| 35 | `self-update` requires the `.sha256` asset, runs the new binary's `--version` before swapping, replaces via `self-replace` | A truncated or wrong download never replaces a working binary; the swap is an atomic rename in the same directory. |
| 36 | Interactive runs offer an update (daily check, 2 s timeout, Y/n, then re-run on the new binary); never in CI, with `--json`, on non-terminals or with `APKG_NO_UPDATE_CHECK` | Users stay current without remembering `self-update`; scripts and pipelines never block on a prompt or a slow network. Declining snoozes that version a day so it does not nag. (Replaces the earlier "no automatic check".) |
| 37 | Galaxy sources via a built-in v3 client, not ansible-galaxy | No ansible-core needed to install; same digest check and cache as OCI; reads ansible.cfg so existing Automation Hub setups work. |
| 38 | First source that has a collection decides its version; `namespaces` pins | ansible-galaxy picks the highest across servers, which lets a public server shadow a private name. |
| 39 | ansible-core is always part of the venv install (bare `ansible-core` unless `--ansible-core`) | A venv of collections without ansible-core is useless; a bare requirement keeps an existing version and lets `requires_ansible` bound it. Branches come from GitHub archives, as in ade. |
| 40 | `--with`/`--seed`/extras join the one uv call; extras are wheel `Requires-Dist` | One resolution for everything, so conflicts surface at once. Checkouts are always reinstalled, so extras recorded in metadata never go stale. |
| 41 | `./.venv` is created by default only for local checkouts | Matches ade for development work, without surprising someone who runs `apkg install cisco.ios` in an arbitrary directory. |
| 42 | bindep check is a warning via `uv tool run bindep` | apkg cannot install system packages and they may matter only to some modules; uv fetches bindep on demand, so no extra install. |
| 43 | Isolation default is `warn`, not ade's `cfg` | Writing `ansible.cfg` into a user's repo by default is intrusive; the warning names the exact copies that win, and `--isolation cfg` (or `APKG_ISOLATION=cfg`) opts in. The ade shim (M9) will default to `cfg` |
| 44 | `--isolation cfg` creates `./ansible.cfg` from a copy of the config in effect instead of editing `~/.ansible.cfg` | ansible-core reads one config file: an empty new file would drop the user's Galaxy servers in that directory, and editing the home file changes every workspace |
| 45 | Shadow check reports only installed collections found earlier on the path; `restrictive` fails on any collection there | Warnings stay actionable; `restrictive` keeps ade's "nothing outside the venv" meaning |
| 46 | Galaxy publishing via the built-in v3 client (`artifacts/collections/` upload, import task polled with backoff to 30 s), not `ansible-galaxy collection publish` | Same servers, credentials and TLS settings as install; import errors and warnings surface in apkg's output. `--server` takes an ansible.cfg name or a URL, like ansible-galaxy's `--server` |
| 47 | `--server` alone publishes only to Galaxy; an explicit `--registry` adds the registry | A registry in `apkg.toml` should not cause a surprise push when someone asked for Galaxy; both in one command is explicit and builds once |
| 48 | Users run only `apkg`; ansible-galaxy and ansible-builder are internal steps that can be replaced without interface changes | Lets apkg drop those dependencies later (see [Roadmap](/apkg/design/roadmap/)) with no change for users |
| 49 | Content types are a descriptor table (`content::TYPES`) plus a `Content` trait; `build`/`publish` dispatch through it, `[project] type` picks a type when manifests for several exist | apkg is meant to package every Ansible content type (AI skills, AI plugins, automation flows). A new type is one module and one table entry; the command line, detection and flag checks do not change. See [content types](/apkg/design/content-types/). |

### ade compatibility and PyPI (M9)

* `ade` is a translation layer, not a second implementation: ade's options
  parse with their own clap definition (every ade option is accepted, even
  ones with no effect), become an `apkg` argv, and that argv parses with
  apkg's own `Cli`. Tests assert the argv and that it parses.
* `ade --version` prints the ade release the command line matches
  (26.11.0), because callers gate features on it; apkg's version stays on
  `apkg --version`.
* PyPI name `ansible-apkg` (`apkg` there is CZ.NIC's packaging tool). The
  wheels are the release binaries repackaged by `packaging/wheel.py` (one
  static musl binary per Linux arch, tagged manylinux2014 + musllinux), not
  a maturin build, so the PyPI binary is byte-identical to the GitHub one.
  Only `apkg` is installed; an `ade` script would overwrite the real ade's.
* A PyPI install belongs to pip: `self-update` refuses, and the update
  prompt becomes a once-a-day "update with uv/pip" line. Detected by
  `ansible_apkg-*.dist-info` in the binary's prefix.

## Dependencies

| Crate | Why |
|---|---|
| clap | CLI parsing, env-aware value enums |
| tokio | async runtime for oci-client |
| oci-client | registry transport: blobs, manifests, referrers, token auth |
| rustls | TLS provider selection (ring) for oci-client's reqwest |
| serde, serde_json, toml, yaml_serde | apkg.toml, galaxy.yml, execution-environment.yml, catalog.json (`yaml_serde` is the maintained successor of `serde_yaml`) |
| flate2, tar | read MANIFEST.json/README from collection tarballs |
| sha2, hex | OCI digests |
| base64 | decode `auth` entries in auth files |
| anyhow, thiserror | error context for users |
| tempfile | introspection script lifecycle; test fixtures |
| chrono | RFC 3339 timestamps for annotations and catalogs |
| tracing, tracing-subscriber | `-v` logging to stderr |
| indicatif | Step spinners; the standard Rust progress crate, handles terminal width and redraws |
| console | Colors and terminal detection (indicatif's own dependency); honors `NO_COLOR`/`CLICOLOR` |
| semver | Collection versions and ranges; the same rules ansible-galaxy applies |
| zip | Writes wheels (deflate only; no other formats compiled in) |
| reqwest | GitHub API and release downloads for `self-update`, the Galaxy v3 client (`multipart` for uploads); already in the tree via oci-client, same rustls/ring TLS |
| self-replace | Atomically replaces the running executable (mitsuhiko; also handles Windows) |

## Testing

- Unit tests per module: config precedence, detection, command lines for
  every Podman call, auth lookup order and helpers, manifest shapes,
  annotation truncation, referrer index merge, catalog parsing with noise.
- `tests/cli.rs`: the binary end to end with a stand-in `ansible-galaxy`
  (`tests/fixtures/bin`), including `--json` and `--dry-run`.
- `tests/registry.rs` (needs `APKG_TEST_REGISTRY`): collection publish and
  the EE attach path (annotate + referrer + discovery) against a real
  registry.
- `tests/registry.rs` also joins stand-in platform images with `apkg index`,
  including the config-platform mismatch and missing-image errors.
- CI `multiarch` job: QEMU via `docker/setup-qemu-action`, publishes the EE
  fixture for `linux/amd64,linux/arm64`, checks the index, the per-platform
  annotations and an arm64 pull, then re-joins the images with `apkg index`.
- CI `toolchain` job: builds `Containerfile.toolchain`, then publishes the
  collection and EE fixtures through the container runtime with real
  `ansible-galaxy`, `ansible-builder` and `podman`.

## Open items (design doc §8)

Media types, path templates and catalog attachment are configuration, with
the design document's values as defaults. Confirm against the Automation
Portal before production use; no code change is needed to adjust them.
