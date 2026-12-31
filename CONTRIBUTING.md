# Contributing

Use disposable Git repos for every test that changes a checkout or ref. Keep private paths, journals, and customer data out of issues and fixtures.

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --release --locked
python3 scripts/test-terminal.py
python3 -B scripts/bench.py --profile smoke --runs 1 --full
```

Changes to cleanup rules need a refusal test and a recovery test. Keep the two skill files identical. Document changes to the JSON schema and update the version for incompatible changes.

## Extended QA

Follow the [ignored file example](docs/DEMO.md#1-make-a-disposable-project) when changing the scanner. Confirm that Git lists `cache/note.txt`, the scan reports `ignored: true` for `landing`, and the picker lets you move that checkout but blocks Delete.

Run the recovery test in a disposable fixture with `cargo test --release --locked --lib -- --ignored`. It exercises 248 merged branches and five individually reviewed tips. It expires the fixture reflogs and runs garbage collection before recovery. Use `PROPTEST_CASES=2048 cargo test --locked --release` for more parser and path cases.

For a local Linux check with Docker, build the image with an empty context. The container needs only the snapshot below. Its test run has no network access.

```sh
docker build -t woodbin-local-qa:0.2 - < scripts/qa.Dockerfile
mkdir -p target/qa/linux/.cargo
cargo vendor --locked target/qa/linux/vendor | sed 's|^directory = .*|directory = "vendor"|' > target/qa/linux/.cargo/config.toml
cp -R Cargo.toml Cargo.lock src tests benches scripts .agents .claude target/qa/linux/
docker run --rm --network=none --cap-drop=ALL --security-opt=no-new-privileges \
  --mount "type=bind,src=$PWD/target/qa/linux,dst=/input,readonly" woodbin-local-qa:0.2
```

Run `cargo audit --deny warnings` with cargo-audit 0.23.0. The [benchmark guide](BENCHMARKS.md) covers the longer timing and concurrency checks.

## Scan limits

Woodbin caps output from each child process at 64 MiB. It waits up to 15 seconds for `lsof`, 60 seconds for ordinary Git and GitHub calls, and 15 minutes for bundle and recovery operations.

## Build pipeline

[GitHub Actions](https://github.com/mattenarle10/woodbin/actions/workflows/ci.yml) checks pull requests and pushes to `main`. Open a pull request to test a feature branch.

Docs changes get one Linux check for whitespace, required files, and matching skills. This covers Markdown at the repo root or under `docs/`, the demo GIF and MP4, and both `SKILL.md` files. To include new skill text in a binary, choose **Run workflow** on `main`.

All other changes, version tags, and manual runs get the full build.

1. Linux and macOS run formatting, Clippy, all Rust tests, a terminal session, and a mixed scan. Each runner tests both commands from its native archive. Mac builds run on Apple Silicon and cross-compile for Intel. Version tags reverse those roles. The Mac runner checks both cross-compiled binaries with `lipo`.
2. Full builds on `main` and version tags require a dependency audit. Pull requests use read-only permissions.
3. The candidate job checks the archive names, SHA-256 digests, executable permissions, and source files. GitHub records [build provenance](https://github.com/actions/attest). The combined artifact is named `woodbin-COMMIT_SHA`.
4. Only a pushed tag matching the Cargo version, such as `v0.2.3`, can create a draft release. Review the artifacts before publishing. A normal push to `main` creates no tag or release.

Only `main` saves compiled dependencies. Pull requests can reuse them. Version tags always build from scratch.

### Verify a candidate

From a checkout of the exact commit, set `run` to the Actions run ID from the URL. Use a fresh directory for each download.

```sh
sha=$(git rev-parse HEAD)
out=$(mktemp -d)
gh run download "$run" -n "woodbin-$sha" -D "$out"
(cd "$out" && shasum -a 256 -c ./*.sha256)
for file in "$out"/*.tar.gz; do
  gh attestation verify "$file" --repo mattenarle10/woodbin --source-digest "$sha"
done
```

Run the Apple Silicon build on Apple hardware before release. GitHub provenance does not include Apple Developer ID signing. Use `bash scripts/package.sh` for local archives. Use `cargo package --locked` to check the crate.

After publishing a tag, use `python3 scripts/formula.py OWNER/REPO VERSION SHA256` to draft a Homebrew formula. Supply the checksum of the GitHub tag tarball referenced in the formula. The separately packaged source archive has a different digest.
