---
title: Publishing collections
description: Publish a collection to Galaxy, Automation Hub, a private Galaxy NG server or an OCI registry, or several at once, and install it back from any of them.
---

One build, any destination. From a collection checkout (`galaxy.yml`):

```sh
apkg publish --server galaxy                       # galaxy.ansible.com
apkg publish --server automation_hub               # a [galaxy_server.NAME] from ansible.cfg
apkg publish --server https://galaxy.example.com/  # a URL, token from the token file
apkg publish --registry quay.io/me                        # OCI artifact for the Automation Portal
apkg publish --server galaxy --registry quay.io/me # both, from the same tarball
apkg publish --server galaxy --dry-run             # build, show what would be uploaded
```

apkg builds the tarball once (with `ansible-galaxy collection build` today,
see the [roadmap](/apkg/design/roadmap/)), then publishes the same bytes to
every destination you name.

## To Galaxy, Automation Hub or Galaxy NG

`--server` takes a server name or a URL:

- **A name** from `[galaxy] server_list` in `ansible.cfg`, with its `url`
  and credentials from `[galaxy_server.NAME]` or the
  `ANSIBLE_GALAXY_SERVER_<NAME>_*` environment variables. With no server
  list, the name `galaxy` is the default server (galaxy.ansible.com unless
  `[galaxy] server` says otherwise) with the token in
  `~/.ansible/galaxy_token`.
- **A URL**, which uses the token file, like `ansible-galaxy collection
  publish --server URL`. A URL that matches a configured server uses that
  server's credentials.

These are the servers and credentials `apkg install` and ansible-galaxy
already use, so an existing setup publishes without changes. Tokens,
Automation Hub's offline token (`auth_url`) and username/password all
work; see [Sources](/apkg/installing/sources/) for the settings.

apkg uploads the tarball to the server's v3 API, then follows the import
until the server accepts or rejects it:

```text
✔ Building collection acme.demo 1.0.0  acme-demo-1.0.0.tar.gz  1.2s
✔ Uploading acme.demo 1.0.0 to galaxy.ansible.com  2.1s
✔ Waiting for galaxy.ansible.com to import acme.demo 1.0.0  38s
✔ collection published: acme.demo 1.0.0
  galaxy:   galaxy.ansible.com acme.demo 1.0.0 (sha256:…)
  ! no changelog found
```

- A rejected import fails the command with the server's error and messages.
- Import warnings are shown after the result.
- `--no-wait` returns after the upload and prints the task to follow.
- `--import-timeout SECS` bounds the wait (default 600).
- A version that is already published is an error (409): Galaxy versions
  are immutable.

On Automation Hub a new upload lands in the namespace's staging repository
until it is approved; that is the server's workflow, not apkg's.

## To an OCI registry

`--registry` (or `APKG_REGISTRY`, or `[registry] url` in `apkg.toml`)
pushes the collection as an OCI artifact: the tarball, its `MANIFEST.json`
as config, the README as a second layer, and OCI plus
`io.ansible.collection.*` annotations, tagged with the collection's
version. See [Build and publish](/apkg/publishing/build-and-publish/) and
[Registry layout](/apkg/reference/registry-layout/).

With `--server` alone, apkg publishes only to Galaxy, even when
`apkg.toml` names a registry. Pass `--registry` as well to publish to both.

## Install it back, from either

```sh
apkg install acme.demo --venv .venv                  # registry first, then the ansible.cfg servers
apkg install quay.io/me/collections/acme/demo:1.0.0 --venv .venv  # straight from the registry
```

`apkg install` resolves `acme.demo`'s collection dependencies across all
your sources (a dependency may live on Galaxy while the collection lives in
your registry), checks every download against its checksum, and installs
the collections, their Python requirements and ansible-core into the venv
in one step.

[cidrblock/apkg-collection-test](https://github.com/cidrblock/apkg-collection-test)
is a small collection that does this round trip in CI: it publishes to a
local registry, then installs it with its Galaxy dependency and Python
packages.

## In CI

Put the Galaxy token in the environment instead of a file:

```sh
export ANSIBLE_GALAXY_SERVER_LIST=release_galaxy
export ANSIBLE_GALAXY_SERVER_RELEASE_GALAXY_URL=https://galaxy.ansible.com/
export ANSIBLE_GALAXY_SERVER_RELEASE_GALAXY_TOKEN="$GALAXY_TOKEN"
apkg publish --server release_galaxy
```
