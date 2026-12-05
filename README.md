# apkg

[![ci](https://github.com/cidrblock/apkg/actions/workflows/ci.yml/badge.svg)](https://github.com/cidrblock/apkg/actions/workflows/ci.yml)
[![docs](https://img.shields.io/badge/docs-cidrblock.github.io%2Fapkg-14b8a6)](https://cidrblock.github.io/apkg/)
[![license](https://img.shields.io/badge/license-MIT-blue)](LICENSE)

Build and publish **Ansible execution environments (EEs)** and
**collections** to an OCI registry, with the metadata the Automation Portal
needs, and **install collections** from Galaxy, Automation Hub or that
registry. One static Rust binary.

**Documentation: <https://cidrblock.github.io/apkg/>**

```text
execution-environment.yml ─► ansible-builder ─► podman build ─► introspect ─► push image + catalog
galaxy.yml ───────────────► ansible-galaxy collection build ──────────────► push OCI artifact
apkg install ─► registry / ansible.cfg Galaxy servers ─► resolve ─► verify ─► one uv install
```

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
wget https://github.com/cidrblock/apkg/releases/download/v0.13.0/apkg-0.13.0-x86_64-unknown-linux-musl.tar.gz
tar xzf apkg-0.13.0-x86_64-unknown-linux-musl.tar.gz
sudo mv apkg-0.13.0-x86_64-unknown-linux-musl/apkg /usr/local/bin/

git clone https://github.com/cidrblock/apkg-ee-test && cd apkg-ee-test
podman login quay.io
apkg doctor --registry quay.io/YOUR_USER
apkg publish --registry quay.io/YOUR_USER      # build, inspect, push image + catalog
```

[Quick start](https://cidrblock.github.io/apkg/getting-started/quick-start-ee/) ·
[Multi-architecture EEs](https://cidrblock.github.io/apkg/publishing/multi-arch/) ·
[Registry layout](https://cidrblock.github.io/apkg/reference/registry-layout/)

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
| `build`, `publish`, `index`, `inspect` | Build and push EEs and collections; join per-platform EEs; read a catalog |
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
