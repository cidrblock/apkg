# apkg

[![ci](https://github.com/cidrblock/apkg/actions/workflows/ci.yml/badge.svg)](https://github.com/cidrblock/apkg/actions/workflows/ci.yml)
[![docs](https://img.shields.io/badge/docs-cidrblock.github.io%2Fapkg-14b8a6)](https://cidrblock.github.io/apkg/)
[![license](https://img.shields.io/badge/license-MIT-blue)](LICENSE)

**One tool for packaging, distributing and developing Ansible content,
upstream and on the platform.** apkg builds, publishes and installs
collections and execution environments (EEs), on Galaxy and Automation Hub
and in your OCI registry, and sets up the environment you develop in. One
static Rust binary.

- **Publish to either.** A collection goes to Galaxy or Automation Hub, to
  your OCI registry with the metadata the Automation Portal reads, or to
  both in one command. EEs go to the registry with a catalog of what is in
  them.
- **Install from either, with everything it needs.** `apkg install`
  resolves a collection's collection dependencies across your registry and
  the Galaxy and Automation Hub servers in `ansible.cfg`, checks every
  download, and installs the collections, their Python packages and
  ansible-core into a virtualenv in one step. Collections install as
  standard Python wheels with uv or pip, so venvs, editable installs and
  extras work the way Python developers expect.
- **Develop in the same tool.** One command gives a collection checkout a
  ready virtualenv: editable install, test requirements, the ansible-core
  you choose. apkg also runs ansible-dev-environment's (ade) command line,
  so tox-ansible and VS Code work unchanged.

**Use `apkg` where you used `ansible-galaxy collection`,
`ansible-builder` and `ade`.** apkg runs ansible-galaxy and ansible-builder
for you where it needs them today. Your commands stay the same as apkg
takes over more of that work itself
([roadmap](https://cidrblock.github.io/apkg/design/roadmap/)).

**Built for every Ansible content type.** Collections and EEs are the
first; AI skills, AI plugins and automation flows are planned on the same
commands and registries
([content types](https://cidrblock.github.io/apkg/design/content-types/)).

**Documentation: <https://cidrblock.github.io/apkg/>**

| Instead of | Run |
|---|---|
| `ansible-galaxy collection build` + `publish` | `apkg publish --server galaxy` |
| `ansible-galaxy collection install` | `apkg install` |
| `ansible-builder build` + `podman push` | `apkg publish --registry REGISTRY` |
| `ade install -e .` | `apkg install -e .` (or `apkg ade ...`) |

## Install

```sh
uv tool install ansible-apkg          # or pipx / pip; the PyPI name is ansible-apkg
```

Or a static binary from the
[releases page](https://github.com/cidrblock/apkg/releases) (Linux x86_64
and aarch64, macOS x86_64 and arm64), or
`cargo install --git https://github.com/cidrblock/apkg`. Release binaries
update themselves (`apkg self-update`, and a prompt on interactive runs).
[Installation](https://cidrblock.github.io/apkg/getting-started/installation/)

## Publish an EE

With rootless podman, using the example EE in
[cidrblock/apkg-ee-test](https://github.com/cidrblock/apkg-ee-test):

```sh
wget https://github.com/cidrblock/apkg/releases/download/v0.14.0/apkg-0.14.0-x86_64-unknown-linux-musl.tar.gz
tar xzf apkg-0.14.0-x86_64-unknown-linux-musl.tar.gz
sudo mv apkg-0.14.0-x86_64-unknown-linux-musl/apkg /usr/local/bin/

git clone https://github.com/cidrblock/apkg-ee-test && cd apkg-ee-test
podman login quay.io
apkg doctor --registry quay.io/YOUR_USER
apkg publish --registry quay.io/YOUR_USER      # build, inspect, push image + catalog
```

[Quick start](https://cidrblock.github.io/apkg/getting-started/quick-start-ee/) ·
[Multi-architecture EEs](https://cidrblock.github.io/apkg/publishing/multi-arch/) ·
[Registry layout](https://cidrblock.github.io/apkg/reference/registry-layout/)

## Publish a collection

From a collection checkout (`galaxy.yml`), to Galaxy, Automation Hub or a
private Galaxy NG server named in `ansible.cfg`, to your registry, or both:

```sh
apkg publish --server galaxy                       # galaxy.ansible.com (token from ansible.cfg or ~/.ansible/galaxy_token)
apkg publish --server automation_hub               # any [galaxy_server.NAME] in ansible.cfg
apkg publish --registry quay.io/YOUR_USER                 # OCI artifact for the Automation Portal
apkg publish --server galaxy --registry quay.io/YOUR_USER   # both
```

Then install it, with its collection and Python dependencies, from either
place. [cidrblock/apkg-collection-test](https://github.com/cidrblock/apkg-collection-test)
does the round trip in CI.
[Publishing collections](https://cidrblock.github.io/apkg/publishing/collections/)

## Set up a collection dev environment

From a collection checkout:

```sh
apkg install -e '.[test]'                                    # ./.venv, deps, ansible-core, test requirements
apkg install -e . --python 3.12 --ansible-core devel --seed  # with ansible-dev-tools
apkg install ansible.netcommon --venv .venv                  # from Galaxy or your ansible.cfg servers
apkg list && apkg check
```

Collections come from your registry and the Galaxy and Automation Hub
servers in `ansible.cfg`, with dependencies resolved and every download
verified, then everything goes into the venv in one uv run.
[Quick start](https://cidrblock.github.io/apkg/getting-started/quick-start-dev/) ·
[Sources](https://cidrblock.github.io/apkg/installing/sources/) ·
[Isolation](https://cidrblock.github.io/apkg/installing/isolation/)

## Use it as ade

apkg runs ansible-dev-environment's command line, so tox-ansible and the
VS Code extension work unchanged:

```sh
apkg ade install -e --venv .venv --acv 2.19 --no-seed --im none .
ln -s "$(command -v apkg)" ~/.local/bin/ade      # then plain `ade ...`
```

[ade's command line](https://cidrblock.github.io/apkg/ade/command-line/) ·
[apkg compared with ade](https://cidrblock.github.io/apkg/ade/comparison/)

## Commands

| Command | |
|---|---|
| `build`, `publish`, `index`, `inspect` | Build EEs and collections; publish to a registry, Galaxy or Automation Hub; join per-platform EEs; read a catalog |
| `install` | Collections from Galaxy, Automation Hub, a registry, tarballs or checkouts; EEs |
| `list`, `tree`, `check`, `uninstall` | Manage installed collections |
| `doctor` | Preflight checks |
| `self-update` | Update a release binary |
| `ade ...` | ansible-dev-environment's command line |

Every option: [command reference](https://cidrblock.github.io/apkg/reference/cli/).
Configuration: [`apkg.toml`](https://cidrblock.github.io/apkg/reference/configuration/).

## Development

```sh
scripts/dev/check.sh          # fmt, clippy -D warnings, tests
cd docs && npm ci && npm run dev
```

[Contributing](https://cidrblock.github.io/apkg/development/contributing/) ·
[Architecture and decisions](https://cidrblock.github.io/apkg/design/architecture/)

## License

[MIT](LICENSE)
