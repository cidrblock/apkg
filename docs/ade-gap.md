# apkg vs ade (ansible-dev-environment): gap analysis and plan

Compared against ansible/ansible-dev-environment `main` (December 2026) and
its callers: tox-ansible (`ade install [-e] . / -r FILE --venv DIR --acv V
--no-seed --im none`, tolerating exit code 2), the vscode-ansible creator
flow, ansible-dev-tools (bundles ade) and the pytest-ansible docs.

## Verdict

**Viable; not yet a drop-in replacement.** Since v0.9.0 apkg covers ade's
core loop (venv + collections + one Python resolution + editable) for
collections on Galaxy, Automation Hub and OCI registries, with the same
`ansible.cfg` servers and tokens. ade's environment flags and management
subcommands are still missing; Milestones 6–9 below close that.

## Feature comparison

| ade | apkg today | Gap |
|---|---|---|
| Collections from Galaxy / Automation Hub (via `ansible-galaxy`, honors `ansible.cfg` servers and tokens) | Done in M5 (v0.9.0): native v3 client, same `ansible.cfg` servers and tokens | — |
| git / URL / tarball sources in `requirements.yml` | Tarball files and URLs done (M5); git rejected | later (git) |
| `--venv` (default `.venv`, created) | `--venv`; else `$VIRTUAL_ENV`, else `.venv` only if it exists | Small: M6 makes `.venv` the default when `-e` is used |
| `-p/--python` interpreter | None (`uv venv` default) | M6. Flag clash: apkg `-p` is ansible-galaxy's `--collections-path` |
| `--acv` ansible-core version, branch or URL (`devel`, `stable-2.16`) | ansible-core only via `requires_ansible`; none if absent | M6 |
| `--seed` ansible-dev-tools (default on), `--adtv` | None | M6 (opt-in) |
| `-e '.[test]'` → `test-requirements.txt` | Not supported | M6 |
| Python deps via ansible-builder introspect | `requirements.txt`, `meta/execution-environment.yml`, `pyproject.toml` | Parity in practice |
| bindep system-package check | None | M6 (`uvx bindep -b`, warning) |
| Isolation `cfg` / `restrictive` / `none` | None | M7 |
| Local non-editable install (copies git-tracked files) | `-e` only | M6 |
| `--cpi` source-requirements.yml, `--ssp`, `--uv/--no-uv` | None | M6 (small) |
| `list`, `inspect`, `tree`, `check`, `uninstall` | None | M8. Easier for apkg: its wheels are real pip distributions, so uninstall/list/check are `uv pip` operations |
| `ade` CLI contract used by tox-ansible, vscode-ansible | None | M9 |
| Distribution: PyPI (`uv tool install`), in ansible-dev-tools and the dev-tools image | GitHub release binaries, `self-update` | M9 (PyPI wheel via maturin `bindings = "bin"`) |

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

**M6 — Environment flags.** `--python`, `--ansible-core VERSION|BRANCH|URL`
(always install ansible-core; default from `requires_ansible`), `--seed`
(off by default; on in the ade shim), `.[test]` extras, local
non-editable path installs, `--system-site-packages`, `--installer
uv|pip`, bindep check as a warning.

**M7 — Isolation.** Detect collections in `~/.ansible/collections`,
`/usr/share/ansible/collections` and `ANSIBLE_COLLECTIONS_PATH` that shadow
the venv: warn by default, `--isolation restrictive` fails, `cfg` writes
`ansible.cfg` as ade does.

**M8 — Management.** `apkg list|tree|check|uninstall --venv DIR`, built on
the collection wheels' metadata and `uv pip` (`uninstall` removes the
`ansible-collection-*` distribution; `check` adds collection-range checks
to `uv pip check`).

**M9 — Adoption.** An `ade`-compatible entry point (same binary invoked as
`ade`, mapping `-p/--python`, `--acv`, `--im`, `--seed`, exit codes) so
tox-ansible and vscode-ansible work unchanged; a PyPI wheel so
`uv tool install apkg` and ansible-dev-tools can ship it. Then propose the
switch to the ade, tox-ansible and dev-tools owners.
