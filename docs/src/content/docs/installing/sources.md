---
title: Sources
description: Where collections come from - your registry, Galaxy and Automation Hub - and how to pin namespaces.
---

## Default

With no `[[source]]` in `apkg.toml`, apkg asks, in order:

1. your registry (`--registry`, `APKG_REGISTRY` or `[registry] url`), if
   one is set;
2. every Galaxy server `ansible-galaxy` would use, from `ansible.cfg`.

With no registry configured, dependencies of a full reference
(`host/prefix/collections/ns/name:tag`) are looked up under the same
`host/prefix` first.

## ansible.cfg

apkg finds and reads `ansible.cfg` as ansible-core does (`$ANSIBLE_CONFIG`,
`./ansible.cfg`, `~/.ansible.cfg`, `/etc/ansible/ansible.cfg`), so an
existing Automation Hub setup works unchanged:

- `[galaxy] server_list` and `[galaxy_server.NAME]` sections (`url`,
  `token`, `auth_url`, `client_id`, `client_secret`, `username`,
  `password`, `validate_certs`, `timeout`);
- the `ANSIBLE_GALAXY_SERVER_<NAME>_<KEY>` environment overrides;
- `[galaxy] server`, `ignore_certs`, `server_timeout`, and the token file
  (`token_path`, default `~/.ansible/galaxy_token`) for the default server.

Authentication follows ansible-galaxy's order: username (Basic), then
`auth_url` (an Automation Hub offline token, exchanged for an access
token), then token.

## First source wins

Sources are tried in order, and **the first that has a collection at all
decides its version**. Later sources are never asked for a higher one.

This is a deliberate difference from ansible-galaxy, which takes the
highest version across all servers, so a public server can shadow a
private collection with the same name.

A source that answers 404 or an empty list counts as "not there", as does
a registry that denies access to a repository (quay.io does for
repositories that don't exist); if nothing has the collection, the error
says what each source answered. Network and authentication errors on a
Galaxy server stop the install.

## `[[source]]`

`[[source]]` entries in `apkg.toml` replace the default list. `namespaces`
pins those namespaces to that source: they are looked up nowhere else.

```toml
[[source]]                 # private collections: only from here
type = "registry"
url = "registry.internal/platform"
namespaces = ["acme"]

[[source]]
type = "galaxy"
name = "hub"
url = "https://hub.internal/api/galaxy/"
token_env = "HUB_TOKEN"    # the variable holding the token, never the token

[[source]]
type = "ansible-cfg"       # the ansible.cfg servers, in their order
```

## One source for a run or an entry

- `--server NAME|URL` (`-s`, as in ansible-galaxy) uses that one source for
  everything. A URL that is not in `ansible.cfg` is a Galaxy server using
  the token file's token.
- `source:` on a requirements.yml entry does the same for that entry; its
  dependencies use the normal list.
