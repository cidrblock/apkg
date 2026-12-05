---
title: "ade's command line"
description: "Run tox-ansible, the VS Code extension and ade scripts on apkg, unchanged."
---

apkg runs ansible-dev-environment's (ade's) command line, so tools written
for ade work without changes: tox-ansible, the VS Code extension's
"create collection" flow, and scripts.

```sh
apkg ade install -e --venv .tox/py --acv 2.19 --no-seed --im none .
# or, with a link named ade on PATH:
ln -s "$(command -v apkg)" ~/.local/bin/ade
ade install --venv .venv --editable . --im=cfg
```

Started under the name `ade` (a link or a copy), or as `apkg ade ...`, apkg
parses ade's options, turns them into the matching `apkg` command
(`src/ade/translate.rs`) and runs it. `-v` prints that command.

## Contract

| ade behaviour | apkg as ade |
| --- | --- |
| `ade --version` prints its version alone | Prints `26.11.0`, the ade release whose command line this matches. The VS Code extension compares it with its minimum (25.4.0). |
| Exit 0 success, 1 error, 2 success with warnings | Same. tox-ansible accepts 0 and 2. Warnings: anything the install report flags (missing system packages, shadowed collections, ignored roles, ...). |
| `Note: All required system packages are installed.` after an install | Printed when the bindep check finds nothing missing (or nothing is declared). The VS Code extension looks for it when the exit code is 2. |
| Venv: `--venv`, else `$VIRTUAL_ENV`, else `.venv`; created if missing | Same. |
| `--seed` on by default (ansible-dev-tools) | Same; `--no-seed` / `ADE_SEED=false` turns it off; `--adtv V` pins the version. |
| `--im` default `cfg` | Same (`restrictive`, `cfg`, `none`). apkg's own default is `warn`. |
| Usage errors exit 2 (argparse) | Same (clap). |

## Options

| ade | apkg |
| --- | --- |
| `install SPEC...` (`ns.name`, `ns.name>=1.0`, `.`, `./dir[test]`) | positional targets |
| `-e/--editable` (one specifier) | `--editable SPEC` |
| `-r/--requirement FILE` | `--requirements-file FILE` |
| `--acv/--ansible-core-version V` (`ADE_ANSIBLE_CORE_VERSION`) | `--ansible-core V` (versions, branches, URLs) |
| `-p/--python P` (`ADE_PYTHON`) | `--python P` (apkg's own `-p` is `--collections-path`) |
| `--seed/--no-seed`, `--adt` (`ADE_SEED`) | `--seed` |
| `--adtv V` (`ADE_ANSIBLE_DEV_TOOLS_VERSION`) | `--with ansible-dev-tools==V` |
| `--im/--isolation-mode` (`ADE_ISOLATION_MODE`) | `--isolation` |
| `--ssp/--system-site-packages` | `--system-site-packages` |
| `--uv/--no-uv` (`ADE_UV`, `SKIP_UV`) | `--installer auto` / `pip` |
| `-v` (`ADE_VERBOSE`) | `-v` |
| `--ansi/--no-ansi`, `NO_COLOR` | colour on/off |
| `--lf/--log-file`, `--la/--log-append` | a copy of the output in that file. Unlike ade, no log file is written unless asked. |
| `--ll/--log-level`, `--cpi` | accepted, no effect (`--cpi` only changed ade's message for `-r`) |
| `list`, `tree`, `check` | `apkg list`, `tree`, `check` on the venv |
| `inspect` | ade's JSON: each collection's `MANIFEST.json` (or `galaxy.yml` for a checkout) with `collection_info.requirements` from its `*requirements*.txt` and `bindep.txt` |
| `uninstall SPEC... / -r FILE` | `apkg uninstall`; a path is read from its `galaxy.yml` |

## Differences worth knowing

* Collections come from apkg's sources (registry, Galaxy and Automation Hub
  from `ansible.cfg`), installed natively; ade runs `ansible-galaxy`.
* Several extras and several specifiers per install are fine; ade allows one
  extra.
* `--seed` installs ansible-dev-tools, which depends on the real
  ansible-dev-environment. Inside an activated venv, its `ade` comes first
  on `PATH`.

## Getting `ade` on PATH

The PyPI wheel (`ansible-apkg`) installs only `apkg`, so it never replaces
the real ade's command. Use `apkg ade ...`, or link `ade` to apkg. The
switch for tox-ansible and ansible-dev-tools is up to their owners.
