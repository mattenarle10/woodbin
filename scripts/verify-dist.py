"""Verify the exact release set before GitHub signs it."""
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tarfile


def check(dist, version, tag=None):
    if tag is not None and tag != f"v{version}":
        raise ValueError(f"Tag {tag} does not match Cargo version {version}")
    platforms = ("x86_64-unknown-linux-gnu", "x86_64-apple-darwin", "aarch64-apple-darwin", "source")
    archives = [f"woodbin-{version}-{platform}.tar.gz" for platform in platforms]
    expected = set(archives) | {f"{name}.sha256" for name in archives}
    mismatch = {p.name for p in dist.iterdir()} ^ expected
    if mismatch:
        raise ValueError(f"Missing or unexpected files: {sorted(mismatch)}")
    for name in archives:
        archive = dist / name
        digest = hashlib.sha256(archive.read_bytes()).hexdigest()
        if (dist / f"{name}.sha256").read_text().split() != [digest, name]:
            raise ValueError(f"Invalid checksum for {name}")
        with tarfile.open(archive) as package:
            members = set(package.getnames())
            if name.endswith("-source.tar.gz"):
                tracked = set(subprocess.check_output(["git", "ls-files"], text=True).splitlines())
                if members != tracked:
                    raise ValueError(f"Source differs from Git: {sorted(members ^ tracked)}")
                for file in tracked:
                    if package.extractfile(file).read() != Path(file).read_bytes():
                        raise ValueError(f"Source file changed: {file}")
            else:
                for binary in ("wb", "woodbin"):
                    entry = package.getmember(binary)
                    if not entry.isfile() or not entry.mode & 0o111 or not entry.size:
                        raise ValueError(f"Invalid {binary} in {name}")
        print(f"Verified {name}")


if __name__ == "__main__":
    metadata = subprocess.check_output(["cargo", "metadata", "--locked", "--no-deps", "--format-version", "1"])
    version = json.loads(metadata)["packages"][0]["version"]
    tag = os.environ["GITHUB_REF_NAME"] if os.getenv("GITHUB_REF_TYPE") == "tag" else None
    check(Path("target/dist"), version, tag)
