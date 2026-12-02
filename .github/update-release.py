"""Update installation metadata from one published SHA256SUMS file."""

import argparse
import base64
import json
from pathlib import Path
import re


def version(text):
    if not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", text):
        raise ValueError(f"invalid release version: {text}")
    return tuple(map(int, text.split(".")))


def update(root, tag, checksums, repository="nostalume/tuckin"):
    if not tag.startswith("v"):
        raise ValueError("release tag must start with v")
    number = tag[1:]
    incoming = version(number)
    hashes = {}
    for line in checksums.splitlines():
        match = re.fullmatch(r"([0-9a-fA-F]{64}) [ *](\S+)", line)
        if match is None or match[2] in hashes:
            raise ValueError("SHA256SUMS needs distinct filenames and SHA-256 digests")
        hashes[match[2]] = match[1].lower()

    platforms = {"x86_64-linux": "linux-x86_64", "aarch64-darwin": "macos-aarch64"}
    archives = {
        system: {"platform": platform, "hash": "sha256-" + base64.b64encode(
            bytes.fromhex(hashes[f"tuckin-{platform}.tar.gz"])
        ).decode("ascii")}
        for system, platform in platforms.items()
    }
    windows = hashes["tuckin-windows-x86_64.zip"]
    changes = []
    for filename in ["tuckin.json", ".github/release.json"]:
        path = root / filename
        original = path.read_text(encoding="utf-8")
        document = json.loads(original)
        if version(document["version"]) > incoming:
            continue
        document["version"] = number
        if filename == "tuckin.json":
            document["architecture"]["64bit"].update(
                url=f"https://github.com/{repository}/releases/download/{tag}/tuckin-windows-x86_64.zip",
                hash=windows,
            )
        else:
            document["repository"] = repository
            document["archives"] = archives
        updated = json.dumps(document, indent=2) + "\n"
        if updated != original:
            changes.append((path, updated))
    for path, contents in changes:
        path.write_text(contents, encoding="utf-8", newline="")
    return [path.relative_to(root).as_posix() for path, _ in changes]


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=Path("."))
    parser.add_argument("--tag", required=True)
    parser.add_argument("--repository", default="nostalume/tuckin")
    parser.add_argument("--checksums", type=Path, required=True)
    args = parser.parse_args()
    for changed in update(args.root, args.tag, args.checksums.read_text(encoding="utf-8"), args.repository):
        print(changed)
