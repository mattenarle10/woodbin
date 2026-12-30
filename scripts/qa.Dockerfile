FROM rust:1.95-trixie
RUN apt-get update && apt-get install -y --no-install-recommends git lsof python3
RUN rustup component add clippy rustfmt
WORKDIR /tmp/woodbin
ENV HOME=/tmp/qa-home CARGO_TARGET_DIR=/tmp/build CARGO_NET_OFFLINE=true
CMD ["sh","-ec","mkdir -p $HOME && cp -R /input/. . && git --version && cargo test --locked --release -- --include-ignored && cargo build --locked --release && ln -s $CARGO_TARGET_DIR target && python3 scripts/test-terminal.py && python3 scripts/bench.py --profile smoke --runs 1 --full"]
