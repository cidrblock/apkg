---
title: Updates
description: How apkg updates itself, and the update prompt on interactive runs.
---

## The prompt

On an interactive run, apkg checks GitHub for a newer release (at most once
a day, with a 2-second timeout, so a slow or offline network never holds a
command up) and asks:

```text
apkg 0.14.0 is available (you have 0.13.0). Update now? [Y/n]
```

Yes (or Enter) updates, then runs your command on the new version. No skips
that version for a day.

It never asks in CI (`CI` set), with `--json`, when stdin or stderr is not a
terminal, or for `apkg self-update`. `APKG_NO_UPDATE_CHECK=1` turns it off.

## self-update

```sh
apkg self-update                    # latest release, if newer
apkg self-update --check            # only report
apkg self-update --version 0.12.0   # a specific version, older too
```

It downloads the archive for this platform, checks it against the release's
`.sha256`, runs the new binary once, then swaps it in atomically. If the
binary's directory is not writable, rerun with permission to write there
(for example `sudo`). A source build on Linux (glibc) is replaced by the
static musl release.

## PyPI installs

An install from PyPI (`ansible-apkg`) belongs to pip or uv, so
`apkg self-update` refuses and names the command to use:
`uv tool upgrade ansible-apkg` or `pip install -U ansible-apkg`. The prompt
becomes a once-a-day line saying the same.
