#!/usr/bin/env python3
"""Fail on internal links in the built site (docs/dist) that lead nowhere.

Usage: python3 docs/scripts/check_links.py   (after npm run build)
Standard library only.
"""

import re
import sys
from pathlib import Path

DIST = Path(__file__).resolve().parents[1] / "dist"
BASE = "/apkg"


def target_exists(path: str) -> bool:
    rel = path[len(BASE):].split("#")[0].split("?")[0].lstrip("/")
    p = DIST / rel
    return p.is_file() or (p / "index.html").is_file()


def main() -> int:
    bad = []
    for page in sorted(DIST.rglob("*.html")):
        for href in re.findall(r'href="([^"]+)"', page.read_text()):
            if href.startswith(BASE + "/") or href == BASE:
                if not target_exists(href):
                    bad.append(f"{page.relative_to(DIST)}: {href}")
            elif href.startswith("/") and not href.startswith("//"):
                bad.append(f"{page.relative_to(DIST)}: {href} (missing {BASE} prefix)")
    for b in bad:
        print(b, file=sys.stderr)
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
