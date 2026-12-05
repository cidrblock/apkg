---
title: Isolation
description: Stop stray copies in ~/.ansible/collections from overriding the collections in your venv.
---

ansible-core searches its collections path (`~/.ansible/collections`,
`/usr/share/ansible/collections`, or whatever `ANSIBLE_COLLECTIONS_PATH`
or `ansible.cfg` say) *before* the virtualenv, and the first copy of a
collection wins. An old copy there silently overrides the one you just
installed.

After every install, apkg names each installed collection that is
overridden this way, which copy wins, and its version. `apkg list`,
`apkg check` and `apkg doctor` report it too.

## `--isolation`

Also accepted as ade's `--isolation-mode` and `--im`; `APKG_ISOLATION` sets
a default.

| Mode | Behaviour |
|---|---|
| `warn` (default) | Install, then report overridden collections. |
| `cfg` | Set `collections_path = .` (or the `-p` directory) in `./ansible.cfg`, so ansible-core uses only this workspace's collections. |
| `restrictive` | Refuse to install while any collection sits on ansible-core's collections path. |
| `none` | No checks. |

## How `cfg` edits ansible.cfg

- It edits `./ansible.cfg` line by line and keeps comments.
- With no `./ansible.cfg`, it creates one as a copy of the config file in
  effect (usually `~/.ansible.cfg`). ansible-core reads only one config
  file, so this keeps your Galaxy and Automation Hub servers working in
  this workspace.
- It never edits `~/.ansible.cfg` (ade does), so other workspaces are
  untouched.
- It refuses when `./ansible.cfg` would not be read: `ANSIBLE_CONFIG`
  names another file, `ANSIBLE_COLLECTIONS_PATH` is set, or the directory
  is world-writable.

## How the path is found

As ansible-core does: `ANSIBLE_COLLECTIONS_PATH`, else `[defaults]
collections_path` in the config file in effect, else
`$ANSIBLE_HOME/collections:/usr/share/ansible/collections`.
`collections_scan_sys_path = false` means the venv isn't searched at all.
For `-p DIR`, only directories before `DIR` on the
path count, and `DIR` missing from the path is its own warning.
