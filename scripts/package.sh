#!/usr/bin/env bash
set -euo pipefail
cargo build --release --locked
version=$(target/release/wb --version | awk '{print $2}')
host=$(rustc -vV | awk '/^host:/ {print $2}')
archive="woodbin-$version-$host.tar.gz"
source_archive="woodbin-$version-source.tar.gz"
mkdir -p target/dist
export COPYFILE_DISABLE=1
shared=(README.md LICENSE BENCHMARKS.md ROADMAP.md CONTRIBUTING.md
        docs/DEMO.md docs/RECOVERY.md docs/media/woodbin.gif docs/media/woodbin.mp4
        .agents/skills/woodbin/SKILL.md .agents/skills/woodbin/agents/openai.yaml
        .claude/skills/woodbin/SKILL.md)
tar -czf "target/dist/$archive" "${shared[@]}" -C target/release wb woodbin
tar -czf "target/dist/$source_archive" "${shared[@]}" .gitignore .github/workflows/*.yml \
    Cargo.toml Cargo.lock src/*.rs src/bin/*.rs tests/*.rs benches/*.rs \
    scripts/*.py scripts/*.sh scripts/qa.Dockerfile
cd target/dist
for file in "$archive" "$source_archive"; do
    shasum -a 256 "$file" > "$file.sha256"
    shasum -a 256 -c "$file.sha256"
done
