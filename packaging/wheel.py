#!/usr/bin/env python3
"""Package a built apkg binary as a PyPI wheel (distribution ansible-apkg).

The wheel holds no Python code: the binary goes to
``ansible_apkg-<version>.data/scripts/apkg``, which pip and uv install as
the ``apkg`` command (``uv tool install ansible-apkg``). The release
workflow runs this once per target on the binaries it already built, so
the wheel carries exactly the release binary.

Linux binaries are static musl builds, so one wheel serves glibc and musl
systems (manylinux2014 + musllinux_1_1 tags).

Usage: wheel.py --version 0.13.0 --target x86_64-unknown-linux-musl \
                --binary path/to/apkg --readme README.md --license LICENSE \
                --out dist/
Standard library only.
"""

from __future__ import annotations

import argparse
import base64
import hashlib
import io
import sys
import zipfile
from pathlib import Path

DIST = "ansible-apkg"
DIST_FILE = "ansible_apkg"
SUMMARY = "Build and publish Ansible execution environments and collections as OCI artifacts; install collections into virtualenvs"
URL = "https://github.com/cidrblock/apkg"

PLATFORMS = {
    "x86_64-unknown-linux-musl": "manylinux_2_17_x86_64.manylinux2014_x86_64.musllinux_1_1_x86_64",
    "aarch64-unknown-linux-musl": "manylinux_2_17_aarch64.manylinux2014_aarch64.musllinux_1_1_aarch64",
    "x86_64-apple-darwin": "macosx_10_12_x86_64",
    "aarch64-apple-darwin": "macosx_11_0_arm64",
}

# Fixed timestamp so the same inputs give the same wheel.
EPOCH = (2020, 1, 1, 0, 0, 0)


def metadata(version: str, readme: str) -> str:
    head = [
        "Metadata-Version: 2.4",
        f"Name: {DIST}",
        f"Version: {version}",
        f"Summary: {SUMMARY}",
        "License-Expression: MIT",
        "License-File: LICENSE",
        f"Project-URL: Homepage, {URL}",
        f"Project-URL: Source, {URL}",
        f"Project-URL: Issues, {URL}/issues",
        "Keywords: ansible,collections,execution-environment,oci",
        "Classifier: Environment :: Console",
        "Classifier: Programming Language :: Rust",
        "Classifier: Topic :: Software Development :: Build Tools",
        "Requires-Python: >=3.8",
        "Description-Content-Type: text/markdown",
    ]
    return "\n".join(head) + "\n\n" + readme


def wheel_file(tag: str) -> str:
    return (
        "Wheel-Version: 1.0\n"
        "Generator: apkg packaging/wheel.py\n"
        "Root-Is-Purelib: false\n"
        + "".join(f"Tag: py3-none-{p}\n" for p in tag.split("."))
    )


def record_line(name: str, data: bytes) -> str:
    digest = base64.urlsafe_b64encode(hashlib.sha256(data).digest()).rstrip(b"=")
    return f"{name},sha256={digest.decode()},{len(data)}"


def build(version: str, target: str, binary: Path, readme: Path, license_: Path, out: Path) -> Path:
    if target not in PLATFORMS:
        sys.exit(f"unknown target {target}; known: {', '.join(PLATFORMS)}")
    tag = PLATFORMS[target]
    dist_info = f"{DIST_FILE}-{version}.dist-info"
    files: list[tuple[str, bytes, int]] = [
        (f"{DIST_FILE}-{version}.data/scripts/apkg", binary.read_bytes(), 0o755),
        (f"{dist_info}/METADATA", metadata(version, readme.read_text()).encode(), 0o644),
        (f"{dist_info}/WHEEL", wheel_file(tag).encode(), 0o644),
        (f"{dist_info}/licenses/LICENSE", license_.read_bytes(), 0o644),
    ]
    record = "\n".join(record_line(n, d) for n, d, _ in files)
    record += f"\n{dist_info}/RECORD,,\n"
    files.append((f"{dist_info}/RECORD", record.encode(), 0o644))

    out.mkdir(parents=True, exist_ok=True)
    path = out / f"{DIST_FILE}-{version}-py3-none-{tag}.whl"
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w", zipfile.ZIP_DEFLATED) as z:
        for name, data, mode in files:
            info = zipfile.ZipInfo(name, EPOCH)
            info.external_attr = (0o100000 | mode) << 16
            info.compress_type = zipfile.ZIP_DEFLATED
            z.writestr(info, data)
    path.write_bytes(buf.getvalue())
    return path


def main() -> None:
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument("--version", required=True)
    p.add_argument("--target", required=True, choices=sorted(PLATFORMS))
    p.add_argument("--binary", required=True, type=Path)
    p.add_argument("--readme", default="README.md", type=Path)
    p.add_argument("--license", default="LICENSE", type=Path, dest="license_")
    p.add_argument("--out", default="dist", type=Path)
    a = p.parse_args()
    print(build(a.version, a.target, a.binary, a.readme, a.license_, a.out))


if __name__ == "__main__":
    main()
