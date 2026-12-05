---
title: Overview
description: What apkg does, how it fits together, and what it needs.
---

apkg is one tool for packaging, distributing and developing Ansible
content, upstream (Galaxy) and on the platform (Automation Hub and your OCI
registry):

- **Publishing.** Build a collection and publish it to Galaxy, Automation
  Hub, a private Galaxy NG server or an OCI registry, or several at once.
  Build an execution environment (EE) and push it to the registry with the
  metadata the Automation Portal needs to discover it.
- **Installing.** Install collections with every dependency they have,
  collection and Python, from any of those places, into a virtualenv or a
  collections directory. In a virtualenv, collections are standard Python
  wheels installed with uv or pip alongside their Python packages.
- **Developing.** Set up a collection development environment the way
  ansible-dev-environment (ade) does, and run ade's command line.

Use `apkg` where you used `ansible-galaxy collection`, `ansible-builder`
and `ade`. Where apkg needs ansible-galaxy or ansible-builder today it runs
them for you, so your commands stay the same as it takes over that work
([roadmap](/apkg/design/roadmap/)).

Collections and EEs are the first content types. The goal is one tool for
every kind of Ansible content, including AI skills, AI plugins and
automation flows as they arrive: same commands, same registries, one
catalog ([content types](/apkg/design/content-types/)).

```text
execution-environment.yml ─► ansible-builder create ─► podman build ─► introspect ─► push image
                                                                                     + catalog (annotations / referrer)
galaxy.yml ───────────────► ansible-galaxy collection build ─┬───────────────────► push OCI artifact
                                                              └───────────────────► upload to Galaxy / Automation Hub

apkg install ─► sources: registry, then ansible.cfg Galaxy / Automation Hub servers
             ─► resolve collection dependencies ─► verify and cache ─► one wheel per collection
             ─► one uv pip install with ansible-core, Python requirements and extras
```

## What it needs

| Task | Needs |
|---|---|
| Install collections | Nothing for `-p`; uv (or the venv's pip) for `--venv` |
| Build and publish collections | `ansible-galaxy` on `PATH`, or podman for the toolchain container |
| Build and publish EEs | Rootless podman (on macOS, a podman machine) |

The Python tools apkg builds with (`ansible-builder`, `ansible-galaxy`) run
from your `PATH` or inside a small pinned container, `apkg-toolchain` (see
[Toolchain runtime](/apkg/publishing/toolchain/)). Collection artifacts are
pushed natively. Installing needs neither ansible-core nor ansible-galaxy.

## Project type

`apkg build` and `apkg publish` detect the project from
`execution-environment.yml` or `galaxy.yml` in `--path` (default `.`). If
a directory has both, set `[project] type` in `apkg.toml`
([content types](/apkg/design/content-types/)).

## Output

apkg shows one line per step instead of the raw output of
`ansible-builder`, `podman` and `ansible-galaxy`:

```text
✔ Generating build context  ansible-builder  6.1s
✔ Building quay.io/me/apkg-ee-test:0.1.0  2m 41s
✔ Inspecting contents  ansible-core 2.18.20 · 3 collections · 37 Python packages · 164 system packages  4.3s
✔ Pushing quay.io/me/apkg-ee-test:0.1.0  sha256:3f1c9a0b2d4e · catalog attached  18.2s
✔ ee published: quay.io/me/apkg-ee-test:0.1.0
```

- **In a terminal**, the running step has a spinner, a timer and the
  tool's latest output line (`STEP 7/14: RUN …`).
- **When piped or in CI**, each step prints a line when it starts and when
  it ends.
- **`-v`** streams the tools' full output under each step heading (`-vv`
  adds debug logs; `RUST_LOG` also works).
- **On failure**, apkg prints the failing step's last 25 output lines and
  saves everything to `.apkg-out/apkg.log`.
- **`--json`** prints the result as JSON on stdout. Progress and tool
  output always go to stderr, so stdout stays machine-readable.

Colors follow `NO_COLOR` and `CLICOLOR` / `CLICOLOR_FORCE`.
