---
title: Managing installed collections
description: List, tree, check and uninstall collections in a venv or collections directory.
---

```sh
apkg list                  # what is installed, how, and which copies are overridden
apkg tree                  # each collection and the collections it depends on
apkg check                 # exits 1 if a requirement is not met
apkg uninstall cisco.ios   # refuses while another collection needs it
```

All four look at `--venv DIR` or `-p DIR`; otherwise `$VIRTUAL_ENV`, then
`./.venv`. They read the venv from disk, with no Python process, and also
see collections that ade or ansible-galaxy installed.

## list

Each collection with its version and how it got there:

| Kind | Meaning |
|---|---|
| wheel | A collection wheel (apkg, or any wheel installer) |
| editable | `apkg install -e`; the checkout is shown |
| unmanaged | In `site-packages/ansible_collections` with no wheel (ansible-galaxy, ade) |
| directory, link | In a `-p` directory |

The venv's ansible-core version and any overriding copies elsewhere on
ansible-core's path are shown too.

## tree

Starts from the collections nothing else needs (or the ones you name) and
shows their collection dependencies, marking missing and out-of-range ones.

## check

- every collection dependency is installed at a version in range;
- the venv's ansible-core meets each collection's `requires_ansible`;
- the Python packages pass `uv pip check` (or `pip check`); `--no-python`
  skips this.

A collection overridden by a copy elsewhere on ansible-core's path is
checked at the version ansible-core will actually load.

## uninstall

- Wheels are removed through uv or pip, so their records stay right. Their
  Python requirements stay installed, as with pip.
- Unmanaged collections and `-p` directories are deleted. For an editable
  install or a `-p` link, the checkout is left alone.
- A collection that others still need is refused, unless they go in the
  same run or you pass `--force`; then apkg lists what is now missing a
  dependency.
- `--dry-run` shows what would be removed.
