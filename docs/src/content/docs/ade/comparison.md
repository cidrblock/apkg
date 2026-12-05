---
title: "apkg compared with ade"
description: "Feature-by-feature comparison with ansible-dev-environment, and how the gap was closed."
---

Compared against ansible/ansible-dev-environment `main` (December 2026) and
its callers: tox-ansible (`ade install [-e] . / -r FILE --venv DIR --acv V
--no-seed --im none`, tolerating exit code 2), the vscode-ansible creator
flow, ansible-dev-tools (bundles ade) and the pytest-ansible docs.

## Verdict

**A drop-in replacement for ade's command line since v0.13.0.** apkg covers
ade's core loop (venv + collections + one Python resolution + editable) for
collections on Galaxy, Automation Hub and OCI registries with the same
`ansible.cfg` servers and tokens (v0.9.0); ade's environment flags (v0.10.0);
isolation (v0.11.0); `list`, `tree`, `check`, `uninstall` (v0.12.0); and
ade's command line itself, run as `ade` or `apkg ade`, with tox-ansible's
and the VS Code extension's exact commands tested (v0.13.0, [command line](/apkg/ade/command-line/)).
Left: the first PyPI upload of `ansible-apkg`, then proposing the switch to
the ade, tox-ansible and ansible-dev-tools owners.

## Feature comparison

| ade | apkg today | Gap |
|---|---|---|
| Collections from Galaxy / Automation Hub (via `ansible-galaxy`, honors `ansible.cfg` servers and tokens) | Done in M5 (v0.9.0): native v3 client, same `ansible.cfg` servers and tokens | — |
| git / URL / tarball sources in `requirements.yml` | Tarball files and URLs done (M5); git rejected | later (git) |
| `--venv` (default `.venv`, created) | `--venv`; else `$VIRTUAL_ENV`, else `./.venv` (created for local checkouts) | Done (M6). Registry/Galaxy targets still need a destination |
| `-p/--python` interpreter | `--python` version or interpreter; checked against an existing venv | Done (M6). Flag clash: apkg `-p` is `--collections-path`; the M9 shim maps it |
| `--acv` ansible-core version, branch or URL (`devel`, `stable-2.16`) | `--ansible-core` (also `2.19`, ranges, `none`); ansible-core always installed | Done (M6) |
| `--seed` ansible-dev-tools (default on), `--adtv` | `--seed` (opt-in); `--with 'ansible-dev-tools==X'` for a version | Done (M6). On by default in the M9 shim |
| `-e '.[test]'` → `test-requirements.txt` | Same lookup, plus `pyproject.toml` optional-dependencies; several extras allowed | Done (M6) |
| Python deps via ansible-builder introspect | `requirements.txt`, `meta/execution-environment.yml`, `pyproject.toml` | Parity in practice |
| bindep system-package check | `uv tool run bindep -b`, warning; `--no-system-check` | Done (M6) |
| Isolation `cfg` / `restrictive` / `none` | Same modes plus `warn` (default: names each shadowed collection); `cfg` never edits `~/.ansible.cfg` | Done (M7) |
| Local non-editable install (copies git-tracked files) | `./dir` and `type: dir` (`git ls-files`, plus new untracked files) | Done (M6) |
| `--cpi` source-requirements.yml, `--ssp`, `--uv/--no-uv` | `--system-site-packages`, `--installer uv\|pip`; `--cpi` ≈ `-r FILE` | Done (M6); `--cpi` mapped in the M9 shim |
| `list`, `inspect`, `tree`, `check`, `uninstall` | `apkg list`, `tree`, `check`, `uninstall` (also reads ade/ansible-galaxy installs); `check` adds `requires_ansible` and shadowing; ade's `inspect` ≈ `apkg --json list` | Done (M8) |
| `ade` CLI contract used by tox-ansible, vscode-ansible | `ade` (binary named `ade`, or `apkg ade`): same options, env vars, defaults, `--version`, exit codes; see [command line](/apkg/ade/command-line/) | Done (M9) |
| Distribution: PyPI (`uv tool install`), in ansible-dev-tools and the dev-tools image | `ansible-apkg` wheels built from the release binaries (`apkg` only); publishing waits on PyPI trusted publishing | Done (M9) except the first PyPI upload |

Where apkg is already ahead: digest-verified, cached downloads; no
ansible-core or ansible-galaxy needed to install; collection dependencies
resolved without a PyPI dependency-confusion path; real pip metadata per
collection (uninstall/upgrade work through pip); EE install and publishing
in the same tool; single static binary.

## Plan

**M5 — Galaxy and Automation Hub sources (decides viability). Done in v0.9.0.**
Native Galaxy v3 API client: list versions, resolve with the existing
resolver, download the tarball and verify the API's sha256, then the same
wheel/venv path as OCI. Sources are an ordered list in `apkg.toml`
(`[[source]]` registry or galaxy, with optional per-namespace pinning) and
can be read from `ansible.cfg` `[galaxy] server_list` + tokens so existing
Automation Hub setups work. Signature verification (`--signature`) after.
Tarball URLs in `requirements.yml` in the same milestone.

**M6 — Environment flags. Done in v0.10.0.** `--python`, `--ansible-core VERSION|BRANCH|URL`
(always install ansible-core; default from `requires_ansible`), `--seed`
(off by default; on in the ade shim), `.[test]` extras, local
non-editable path installs, `--system-site-packages`, `--installer
uv|pip`, bindep check as a warning.

**M7 — Isolation. Done in v0.11.0.** Detect collections in `~/.ansible/collections`,
`/usr/share/ansible/collections` and `ANSIBLE_COLLECTIONS_PATH` that shadow
the venv: warn by default, `--isolation restrictive` fails, `cfg` writes
`ansible.cfg` as ade does.

**M8 — Management. Done in v0.12.0.** `apkg list|tree|check|uninstall --venv DIR`, built on
the collection wheels' metadata and `uv pip` (`uninstall` removes the
`ansible-collection-*` distribution; `check` adds collection-range checks
to `uv pip check`).

**M9 — Adoption. Done in v0.13.0 (PyPI upload pending).** An `ade`-compatible entry point (same binary invoked as
`ade`, mapping `-p/--python`, `--acv`, `--im`, `--seed`, exit codes) so
tox-ansible and vscode-ansible work unchanged; a PyPI wheel so
`uv tool install apkg` and ansible-dev-tools can ship it. Then propose the
switch to the ade, tox-ansible and dev-tools owners.
