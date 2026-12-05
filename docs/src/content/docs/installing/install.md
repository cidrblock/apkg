---
title: Installing collections
description: Install collections and EEs into a virtualenv, a collections directory or a wheel directory.
---

`apkg install` installs collections from your registry (what `apkg publish`
pushed), from Galaxy or Automation Hub (the servers and tokens in your
`ansible.cfg`), from tarballs and from local checkouts, with their
collection and Python dependencies.

```sh
# From Galaxy (or your ansible.cfg servers), with dependencies
apkg install ansible.netcommon --venv .venv

# One server only, by ansible.cfg name or URL
apkg install cisco.ios -s automation_hub

# Unpack into ./collections/ansible_collections/cisco/ios (like ansible-galaxy -p)
apkg install cisco.ios -p ./collections

# A version or a range
apkg install 'cisco.ios:11.7.1' 'ansible.utils:>=6,<7' -p ./collections

# A wheel per collection, for your own uv or pip install
apkg install cisco.ios --wheel-dir ./wheels
uv pip install ./wheels/*.whl

# Everything in a requirements.yml (the ansible-galaxy format)
apkg install -r requirements.yml

# Your checkout, editable or copied
apkg install -e '.[test]'
apkg install . --venv .venv

# Full references need no configured registry; EEs go to podman pull
apkg install quay.io/me/collections/cisco/ios:11.7.1 -p ./collections
apkg install ee:apkg-ee-test:0.1.0
```

## Destinations

| Flag | Result |
|---|---|
| `--venv DIR` | Installed into the virtualenv (created if missing), all collections in one uv or pip run |
| `-p DIR` | Unpacked into `DIR/ansible_collections/<ns>/<name>`, like `ansible-galaxy -p` |
| `--wheel-dir DIR` | One wheel per collection, for your own installer |
| none | `$VIRTUAL_ENV`, else `./.venv` if it exists; a local checkout creates `./.venv` |

## Targets

| Target | Meaning |
|---|---|
| `ns.name` | Newest non-prerelease version |
| `ns.name:1.2.0` or `ns.name==1.2.0` | That version |
| `ns.name:>=1.0,<2` | Highest version in the range |
| `ee:name[:tag]` | EE image, pulled with podman |
| `host/repo[:tag\|@digest]` | Any OCI reference; apkg checks whether it is a collection or an image |
| `-r requirements.yml` | Every entry under `collections:`; see [requirements.yml](/apkg/installing/requirements/) |
| `-e DIR[extras]` | A local checkout with `galaxy.yml`, linked (editable) |
| `.`, `./dir[extras]`, `/abs/dir` | A local checkout, copied (the files git tracks) |
| `path/ns-name-1.0.0.tar.gz`, `https://…/x.tar.gz` | A collection tarball |

## Dependencies

- Collection dependencies (`dependencies` in `MANIFEST.json` or
  `galaxy.yml`) are resolved by apkg and installed too: the highest
  version that satisfies every collection asking for it. Versions you name
  on the command line win.
- If two collections want versions nothing satisfies, apkg stops and names
  both; pick one on the command line (`ansible.utils:6.0.0`).
- `--no-deps` installs only what you named and lists what it skipped.
- Collections never come from PyPI. Their names are never Python
  dependencies, so pip or uv can't pick up a look-alike package there.

## Downloads and reinstalls

- Every download is checked against its digest (registry) or the sha256
  Galaxy publishes, and cached in `~/.cache/apkg` (`APKG_CACHE_DIR` moves
  it).
- The same version already installed is left alone; `--force`
  reinstalls. Local checkouts and tarballs are reinstalled every time,
  since their content can change without a version bump.
- A directory that is not an installed collection (a source checkout) is
  never overwritten without `--force`.
- `--dry-run` resolves everything and shows what would be installed.

## In a virtualenv

Each collection becomes a wheel that installs to
`site-packages/ansible_collections/<ns>/<name>`, where ansible-core finds
it, and declares the collection's Python requirements and its
`requires_ansible` as ansible-core. All wheels, ansible-core and any
`--with` packages go to one `uv pip install` (or the venv's pip when uv is
not installed), so every Python requirement is resolved together and
`pip list`, `pip uninstall` and `uv pip check` all see the collections.

See [Dev environments](/apkg/installing/environments/) for Python,
ansible-core and extras, and [Install design](/apkg/design/install/) for
how it works inside.
