---
title: Roadmap
description: apkg as the single tool for packaging, distributing and developing Ansible content, and how it stops depending on ansible-galaxy and ansible-builder without changing what users run.
---

## Goal

apkg is the one tool for packaging, distributing and developing Ansible
content, upstream (Galaxy) and on the platform (Automation Hub and OCI
registries): build, publish and install collections and execution
environments, and set up development environments.

Today apkg runs `ansible-galaxy` and `ansible-builder` behind the scenes
for two build steps. The long-term plan is for apkg to do that work itself.
Because users only ever run `apkg`, each change happens inside apkg and
nothing changes for them: same commands, same input files, same output.

## Every Ansible content type

Collections and execution environments are the first two content types.
apkg is meant to be the single tool for packaging and distributing every
kind of Ansible content, including:

- **AI skills and AI plugins** for Ansible;
- **automation orchestrator flows**, once their format and runtime are
  settled;
- whatever Ansible content types come later.

The commands stay the same for every type: `apkg build`, `apkg publish`,
`apkg install`. Each type is one descriptor and one implementation inside
apkg ([content types](/apkg/design/content-types/)), so a new type does
not change the command line. New types are OCI-first, since Galaxy serves
only collections and roles, and each carries a catalog record so
Automation Portal can index every type the same way. Where an ecosystem
already has a packaging format, apkg uses it instead of inventing one, and
types that run code or take actions are signed.

## Built on Python ecosystem tooling

Part of the transition is moving Ansible content onto the standard Python
toolchain instead of Ansible-only installers:

- **Collections install as Python wheels.** `apkg install` turns each
  verified collection into a wheel whose requirements are its Python
  packages and ansible-core, then installs everything with one uv (or pip)
  run. A virtualenv is the environment: collections, Python packages and
  ansible-core together, resolved at once, removable with the venv.
- **Standard tools see the result.** `uv pip list`, `pip show`, `pip
  uninstall` and IDEs that read a venv work on collections like any other
  package. Editable installs, extras (`.[test]`) and `--python` versions
  behave the way Python developers expect.
- **apkg itself installs like a Python tool:** `uv tool install
  ansible-apkg`, `pipx` or `pip`.
- **Collections still come only from Ansible sources.** apkg installs
  wheels by path from the collections it resolved and verified, never by
  name from PyPI, so a public package cannot stand in for a collection.

Next steps in this direction follow the phases below: native collection
builds (phase 2) and EE builds that reuse the same resolver and uv
install (phase 3).

## The rule: commands and inputs stay stable

- **Commands.** `apkg build`, `apkg publish`, `apkg install` and their
  options keep their meaning. Which tool does the work underneath is not
  part of the interface. Output names steps (“Building collection”), not
  tools.
- **Inputs.** apkg keeps reading the files people already have:
  `galaxy.yml`, `execution-environment.yml`, `requirements.yml`,
  `requirements.txt`, `bindep.txt` and `ansible.cfg`. No apkg-only format
  is required to move a project to apkg, or to move off it.
- **Outputs.** Collection tarballs install with ansible-galaxy, and EE
  images run in ansible-navigator and AAP, exactly as before.

That is why moving to apkg now matters: once a project builds, publishes
and installs with `apkg`, each later step below is invisible to it.

## Where apkg uses other tools today

| Command | Runs | For |
|---|---|---|
| `apkg build` / `publish` (collection) | `ansible-galaxy collection build` | Building the tarball (`MANIFEST.json`, `FILES.json`, `build_ignore`) |
| `apkg build` / `publish` (EE) | `ansible-builder create`, then `podman build` | Generating the build context and Containerfile; building the image |
| `apkg publish` to Galaxy / Automation Hub | nothing | Native v3 upload and import tracking |
| `apkg publish` to a registry | nothing | Native OCI push |
| `apkg install` | uv (or the venv's pip) | Collections, Python packages and ansible-core in one install; resolution and downloads are native |
| `apkg ade ...` | nothing | Translated to `apkg install` |

ansible-galaxy and ansible-builder run from `PATH` or from the pinned
`apkg-toolchain` container ([Toolchain runtime](/apkg/publishing/toolchain/)).

## Phases

### 1. Everyone on apkg (now)

Everything a collection or EE project needs goes through one tool:

- publish collections to Galaxy, Automation Hub, Galaxy NG or an OCI
  registry, or several at once;
- publish EEs to a registry with a catalog;
- install collections with every collection and Python dependency, from
  any of those sources;
- development environments, and ade's command line for tox-ansible and
  VS Code.

### 2. apkg builds collection tarballs itself

apkg writes the tarball natively: `MANIFEST.json`, `FILES.json` with
per-file checksums, `build_ignore` and the `manifest` directives from
`galaxy.yml`, with fixed timestamps and order so a build is reproducible.

- **Parity first.** A test corpus of real collections (for example
  ansible.netcommon, ansible.utils, cisco.ios, community.general and
  collections that use `manifest:`) is built both ways in CI. The file
  list, `MANIFEST.json` and `FILES.json` must match ansible-galaxy's
  output (timestamps aside), and every tarball must install with
  ansible-galaxy and import on a Galaxy NG test server.
- **Switch with a fallback.** The native build becomes the default once
  the corpus matches. A setting keeps ansible-galaxy available for one or
  more releases in case a project relies on an edge case.
- **Result.** Collections no longer need ansible-galaxy, ansible-core or
  the toolchain container to build.

### 3. apkg generates the EE build itself

apkg reads `execution-environment.yml` (ansible-builder's v3 format) and
generates the build context and Containerfile, then still builds with
podman (or buildah).

- apkg already resolves collection dependencies and their Python and
  system requirements for `apkg install`; the EE build reuses that
  instead of ansible-builder's introspection.
- **Parity first.** A corpus of EE definitions is built both ways. apkg's
  image catalog (ansible-core, Python, collections, Python and system
  packages) gives an exact comparison: the two images must contain the
  same content.
- **Switch with a fallback**, as in phase 2.
- **Result.** EEs no longer need ansible-builder or the toolchain
  container to build; podman or buildah stays.

### 4. New content types

On the content-type foundation (one descriptor and implementation per
type, already in place for EEs and collections), add AI skills and AI
plugins, then automation orchestrator flows once their format is settled.
Each gets OCI media types and a registry path, a catalog record, signing,
and an install location. This phase can run alongside 2 and 3.

### 5. Only standard tooling

With phases 2 and 3 done, building, publishing and installing need only
apkg, the standard Python toolchain (uv or pip, for virtualenvs) and
podman or buildah for images. ansible-galaxy and ansible-builder are no
longer required, and the `apkg-toolchain` image becomes optional.

## What does not change

- ansible-galaxy and ansible-builder keep working and keep being
  supported on their own. apkg stops *depending* on them; it does not
  replace or remove them for anyone who runs them directly.
- ansible-core runs playbooks; podman or buildah builds images. apkg does
  not replace either.
- Formats stay compatible in both directions, so mixing tools during a
  transition is safe.

## Not planned

- A lock file for `apkg install`. Pin versions in the requirements you
  pass instead.
