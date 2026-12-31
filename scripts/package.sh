#!/usr/bin/env bash
set -euo pipefail
version=$(cargo pkgid | awk -F '[#@]' '{print $NF}')
host=$(rustc -vV | awk '/^host:/ {print $2}')
bin=target/release
if [[ $# == 0 ]]; then
    cargo build --release --locked
elif [[ $# == 1 && ( $1 == aarch64-apple-darwin || $1 == x86_64-apple-darwin ) ]]; then
    host=$1
    bin="target/$host/release"
    cargo build --release --locked --target "$host"
else
    echo "Usage: bash scripts/package.sh [aarch64-apple-darwin|x86_64-apple-darwin]" >&2
    exit 2
fi
archive="woodbin-$version-$host.tar.gz"
source_archive="woodbin-$version-source.tar.gz"
mkdir -p target/dist
export COPYFILE_DISABLE=1
shared=(README.md LICENSE BENCHMARKS.md ROADMAP.md CONTRIBUTING.md
        docs/DEMO.md docs/RECOVERY.md docs/media/woodbin.gif docs/media/woodbin.mp4
        .agents/skills/woodbin/SKILL.md .agents/skills/woodbin/agents/openai.yaml
        .claude/skills/woodbin/SKILL.md)
tar -czf "target/dist/$archive" "${shared[@]}" -C "$bin" wb woodbin
files=("$archive")
if [[ $# == 0 ]]; then
    files+=("$source_archive")
    tar -czf "target/dist/$source_archive" "${shared[@]}" .gitignore .github/actionlint.yaml .github/workflows/*.yml \
        Cargo.toml Cargo.lock package.json scripts/wb.cjs src/*.rs src/bin/*.rs tests/*.rs benches/*.rs \
        scripts/*.py scripts/*.sh scripts/qa.Dockerfile
fi
cd target/dist
for file in "${files[@]}"; do
    shasum -a 256 "$file" > "$file.sha256"
    shasum -a 256 -c "$file.sha256"
done
