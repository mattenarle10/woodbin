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

Run the recovery test in a disposable fixture with `cargo test --release --locked --lib -- --ignored`. It exercises 248 merged branches and five individually reviewed tips. It expires the fixture reflogs and runs garbage collection before recovery. Use `PROPTEST_CASES=2048 cargo test --locked --release` for more parser and path cases.

For a local Linux check with Docker, build the image with an empty context. The container needs only the snapshot below. Its test run has no network access.

```sh
docker build -t woodbin-local-qa:0.2 - < scripts/qa.Dockerfile
mkdir -p target/qa/linux/.cargo
cargo vendor --locked target/qa/linux/vendor | sed 's|^directory = .*|directory = "vendor"|' > target/qa/linux/.cargo/config.toml
cp -R Cargo.toml Cargo.lock src tests benches scripts target/qa/linux/
docker run --rm --network=none --cap-drop=ALL --security-opt=no-new-privileges \
  --mount "type=bind,src=$PWD/target/qa/linux,dst=/input,readonly" woodbin-local-qa:0.2
```

Run `cargo audit --deny warnings` with cargo-audit 0.23.0. The [benchmark guide](BENCHMARKS.md) covers the longer timing and concurrency checks.

## Release candidates

Run `bash scripts/package.sh` for local binary and source archives with separate checksums. The manual workflow builds on Linux and macOS and requests [GitHub artifact attestations](https://docs.github.com/en/actions/how-tos/secure-your-work/use-artifact-attestations/use-artifact-attestations). It does not publish a release. GitHub provenance and Apple Developer ID signing are separate steps.

After a public tag exists, run `python3 scripts/formula.py OWNER/REPO VERSION SHA256` with the source archive digest. The script prints a Homebrew formula for review. Use `cargo package --locked` to check the crate before publication.
