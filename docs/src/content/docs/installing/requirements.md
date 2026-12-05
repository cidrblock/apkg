---
title: requirements.yml
description: The ansible-galaxy requirements format, as apkg reads it.
---

`apkg install -r requirements.yml` reads the ansible-galaxy format, so one
file serves both tools.

```yaml
collections:
  - ansible.utils                       # newest
  - name: cisco.ios
    version: ">=11.0.0,<12.0.0"
  - name: acme.internal
    source: hub                         # an ansible.cfg server name or a URL
  - name: quay.io/me/collections/acme/demo:1.2.0   # a full OCI reference
  - name: ./dist/acme-demo-1.0.0.tar.gz
    type: file
  - name: https://example.com/acme-tools-2.0.0.tar.gz
    type: url
  - name: ../acme.local
    type: dir                           # a local checkout, copied
```

| Key | Values |
|---|---|
| `name` | `ns.name`, a full OCI reference, a path or a URL |
| `version` | A range, an exact version, `==x.y.z` or `*` (not with a full reference) |
| `source` | An `ansible.cfg` server name or URL; that entry only |
| `type` | absent, `galaxy` or `oci` (looked up in the sources), `file`, `url`, `dir` |

- `signatures:` is ignored with a warning; `roles:` are skipped with a
  warning.
- `type: git` and `subdirs`, unknown keys, and a roles-only file (a
  top-level list) are errors.
- EEs can't go in requirements.yml, since ansible-galaxy rejects any other
  key or type. Install them as targets (`ee:name:tag`).
- `-r` can be repeated and mixed with targets and `-e`; everything is
  resolved together.
