# CI image: everything runs here, built with docker buildx on GitHub-hosted runners (ubuntu-24.04 for
# x86_64, ubuntu-24.04-arm for the native arm64 stages). The crate has no dependency, so no stage
# needs a token. Tools are installed before `COPY . .`, so a new commit does not install them again.
FROM rust:1.99.1-bookworm AS toolchain
ARG TARGETARCH
RUN rustup component add rustfmt clippy && rustup target add aarch64-unknown-linux-gnu \
    && if [ "$TARGETARCH" = amd64 ]; then \
         apt-get update && apt-get install -y --no-install-recommends gcc-aarch64-linux-gnu libc6-dev-arm64-cross \
         && rm -rf /var/lib/apt/lists/* \
         && printf '[target.aarch64-unknown-linux-gnu]\nlinker = "aarch64-linux-gnu-gcc"\n' >> "$CARGO_HOME/config.toml"; \
       fi
WORKDIR /src

FROM toolchain AS src
COPY . .

# The checks run in the build, so a red check fails the build.
FROM src AS ci
RUN cargo fmt --check
RUN cargo clippy --locked --all-targets -- -D warnings
RUN cargo clippy --locked --all-targets --target aarch64-unknown-linux-gnu -- -D warnings
RUN cargo test --locked --no-fail-fast

# Native arm64 tests, built on an arm64 runner.
FROM src AS arm64
RUN cargo test --locked --no-fail-fast

# Fuzzing (fuzz.yml): nightly and cargo-fuzz, with the targets built into the image (with
# AddressSanitizer, the cargo-fuzz default). The workflow runs it with `docker create` + `docker start`,
# so a build cache hit cannot skip the fuzzing.
FROM toolchain AS fuzz-tools
RUN rustup toolchain install nightly-2026-11-15 --profile minimal \
    && cargo install cargo-fuzz --locked --version 0.13.1

FROM fuzz-tools AS fuzz
COPY . .
RUN cargo +nightly-2026-11-15 fuzz build --fuzz-dir tests/fuzz
