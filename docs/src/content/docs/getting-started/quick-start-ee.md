---
title: "Quick start: publish an EE"
description: Build an execution environment and push it with its catalog, end to end.
---

Try it end to end with the example EE in
[cidrblock/apkg-ee-test](https://github.com/cidrblock/apkg-ee-test)
(ansible-core 2.18 and `cisco.ios`). You need Linux with rootless podman
(on macOS, a podman machine). No Python or Rust.

```sh
# 1. Install apkg (Linux x86_64 shown; other builds are on the releases page)
wget https://github.com/cidrblock/apkg/releases/download/v0.13.0/apkg-0.13.0-x86_64-unknown-linux-musl.tar.gz
tar xzf apkg-0.13.0-x86_64-unknown-linux-musl.tar.gz
sudo mv apkg-0.13.0-x86_64-unknown-linux-musl/apkg /usr/local/bin/

# 2. Get an EE definition
git clone https://github.com/cidrblock/apkg-ee-test
cd apkg-ee-test

# 3. Log in to the registry (apkg reads podman's credentials)
podman login quay.io

# 4. Preflight
apkg doctor --registry quay.io/YOUR_USER

# 5. Build locally and list what is in the image
apkg build
apkg inspect localhost/apkg-ee-test:0.1.0

# 6. Build and push the image with its catalog
apkg publish --registry quay.io/YOUR_USER

# 7. See what landed, with plain registry GET calls
./show-manifests.sh quay.io/YOUR_USER/apkg-ee-test:0.1.0
```

`show-manifests.sh` prints the image manifest and its `io.ansible.ee.*`
annotations, the referrers list, the catalog referrer's manifest and a
summary of the catalog. quay.io makes new repositories private: make it
public, or set `REGISTRY_USER` and `REGISTRY_PASSWORD` for the script.

## Next

- [Build and publish](/apkg/publishing/build-and-publish/): every option.
- [Multi-architecture EEs](/apkg/publishing/multi-arch/): amd64 and arm64
  under one tag.
- [Registry layout](/apkg/reference/registry-layout/): exactly what is
  pushed.
