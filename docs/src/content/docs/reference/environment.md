---
title: Environment variables
description: Environment variables apkg reads.
---

## apkg

| Variable | Effect |
|---|---|
| `APKG_REGISTRY` | Default registry (`--registry`) |
| `APKG_RUNTIME` | Default toolchain runtime (`--runtime`) |
| `APKG_TOOLCHAIN_IMAGE` | Toolchain image (`--toolchain-image`) |
| `APKG_ISOLATION` | Default `--isolation` mode for `apkg install` |
| `APKG_CACHE_DIR` | Download cache (default `$XDG_CACHE_HOME/apkg`, else `~/.cache/apkg`) |
| `APKG_NO_UPDATE_CHECK` | `1` turns off the update check on interactive runs |
| `RUST_LOG` | Log filter, like `-v` / `-vv` |
| `NO_COLOR`, `CLICOLOR`, `CLICOLOR_FORCE` | Colour output |
| `CI` | When set, apkg never asks to update |
| `GH_TOKEN`, `GITHUB_TOKEN` | Only raise GitHub's rate limit for update checks |

## Read as other tools read them

| Variable | Used for |
|---|---|
| `VIRTUAL_ENV` | Default venv for `install`, `list`, `tree`, `check`, `uninstall` |
| `ANSIBLE_CONFIG` | Which `ansible.cfg` is in effect |
| `ANSIBLE_GALAXY_SERVER_LIST`, `ANSIBLE_GALAXY_SERVER_<NAME>_<KEY>`, `ANSIBLE_GALAXY_TOKEN_PATH` | Galaxy server settings, as ansible-galaxy (passed by name into the toolchain container) |
| `ANSIBLE_COLLECTIONS_PATH`, `ANSIBLE_HOME` | ansible-core's collections path, for isolation checks |
| `REGISTRY_AUTH_FILE`, `XDG_RUNTIME_DIR`, `DOCKER_CONFIG` | Registry credentials, in podman's order |

In ade mode, ade's own variables (`ADE_ANSIBLE_CORE_VERSION`, `ADE_PYTHON`,
`ADE_SEED`, `ADE_ISOLATION_MODE`, `ADE_UV`, `SKIP_UV`, `ADE_VERBOSE`, and
the rest) apply; see [ade's command line](/apkg/ade/command-line/).
