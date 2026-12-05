---
title: "Quick start: a collection dev environment"
description: Set up a venv for working on a collection, the way ade does, in one command.
---

From a collection checkout (a directory with `galaxy.yml`):

```sh
apkg install -e '.[test]'
```

That one command:

1. creates `./.venv` (no venv was active);
2. links your checkout into it, so edits apply at once;
3. resolves the collections in your `galaxy.yml` `dependencies` from your
   registry and the Galaxy or Automation Hub servers in `ansible.cfg`, and
   checks each download against its checksum;
4. installs ansible-core (the newest your collections allow), every
   collection's Python requirements and your `test-requirements.txt` in a
   single uv run;
5. checks the collections' `bindep.txt` system packages, and warns if an
   old copy in `~/.ansible/collections` would shadow the venv's.

Choose the Python, the ansible-core version and the tools:

```sh
apkg install -e '.[test]' --python 3.12 --ansible-core devel --seed
```

`--ansible-core` takes a version (`2.19` for the newest 2.19.x), a range, a
branch or tag (`devel`, `stable-2.18`), a URL, or `none`. `--seed` adds
ansible-dev-tools.

Then look at what you have:

```sh
apkg list     # each collection, its version and how it was installed
apkg tree     # collection dependencies
apkg check    # exits 1 if a requirement is not met
```

## Already using ade?

Use the same command line:

```sh
apkg ade install -e --venv .venv --acv 2.19 --no-seed --im none .
```

See [ade's command line](/apkg/ade/command-line/).

## Next

- [Installing collections](/apkg/installing/install/): every target form.
- [Sources](/apkg/installing/sources/): registry, Galaxy, Automation Hub.
- [Dev environments](/apkg/installing/environments/): Python, ansible-core,
  extras, system packages.
