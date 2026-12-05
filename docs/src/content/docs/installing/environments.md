---
title: Dev environments
description: Python, ansible-core, extras, extra packages and system packages - an ade-style environment in one install.
---

Everything ade sets up around a collection happens in the same single
install as the collections themselves.

```sh
apkg install -e '.[test]' --python 3.12 --ansible-core devel --seed
```

## ansible-core

ansible-core is always installed into the venv: the newest that every
collection's `requires_ansible` allows, or what is already there. Choose
with `--ansible-core`:

| Value | Installs |
|---|---|
| `2.19.4` | exactly 2.19.4 |
| `2.19` | the newest 2.19.x |
| `'>=2.17,<2.20'` | a range, as given |
| `devel`, `stable-2.18`, `v2.19.0` | that branch or tag from github.com/ansible/ansible |
| `https://…` | that URL |
| `none` | nothing; ansible-core is left out |

A conflict with a collection's `requires_ansible` is reported by uv's
resolver.

## More packages

- `--with PKG` (repeatable) adds Python requirements to the same
  resolution: `--with pytest-ansible --with 'molecule>=25'`.
- `--seed` adds ansible-dev-tools (`--with 'ansible-dev-tools==X'` pins a
  version).

## Python and the venv

- A new venv uses `--python`: a version uv downloads if needed (`3.12`), or
  an interpreter path. With pip, `3.12` means `python3.12` on `PATH`.
- `--system-site-packages` is passed to venv creation.
- An existing venv is used as is, but a `--python` version must match the
  venv's Python; a mismatch is an error rather than a silent reuse.
- `--installer uv|pip` overrides the choice (default: uv if installed).
- With no `--venv`: `$VIRTUAL_ENV`, else `./.venv` if it exists. A local
  checkout target creates `./.venv`, as ade does; Galaxy and registry
  targets need a destination.

## Local checkouts

- `-e DIR` links the checkout into the venv, so edits apply at once
  (`ansible-doc` and modules see them immediately). Your `galaxy.yml`
  `dependencies` are resolved like any other collection's.
- `./DIR` copies it like a released collection: the files git tracks plus
  new untracked ones, minus ignored files. Outside git, everything except
  `.git`, `__pycache__`, `.tox`, `.venv`, `.mypy_cache` and `*.pyc`.
- **Extras**, `DIR[test]` or `DIR[test,lint]`, add each extra's
  requirements, looked up as ade does: `<extra>-requirements.txt`, then
  `requirements-<extra>.txt`, plus `[project.optional-dependencies]` in
  `pyproject.toml`. A missing extra is an error.

## System packages

After installing, apkg merges each collection's system requirements
(`dependencies.system` in `meta/execution-environment.yml`, else
`bindep.txt`) and checks them with `uv tool run bindep`. Missing packages
are a warning naming the collections that need them; apkg never installs
system packages. `--no-system-check` skips the check.
