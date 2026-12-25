# CI image: everything runs here, built with docker buildx on GitHub-hosted runners (ubuntu-24.04 for
# x86_64, ubuntu-24.04-arm for the native arm64 stages). The crate has no dependency, so no stage
# needs a token. Tools are installed before `COPY . .`, so a new commit does not install them again.
FROM rust:1.100.1-bookworm AS toolchain
# Docker Hub has no rust:1.101 image yet, so rustup installs the compiler.
RUN rustup toolchain install 1.101.0 --profile minimal -c rustfmt,clippy && rustup default 1.101.0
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
RUN cargo test --locked --no-fail-fast && LCMS_SIMD=scalar cargo test --locked --no-fail-fast

# Native arm64 tests, built on an arm64 runner.
FROM src AS arm64
RUN cargo test --locked --no-fail-fast && LCMS_SIMD=scalar cargo test --locked --no-fail-fast

# The lcms2 2.12 core, CI only: a sparse checkout of the pinned commit, so the GPL plugins are not
# even fetched. `-ffp-contract=off` makes x86_64 and arm64 do the same arithmetic (docs/parity.md).
# The second library is the default arithmetic of the compiler, for information.
FROM debian:bookworm AS c-oracle
RUN apt-get update && apt-get install -y --no-install-recommends gcc libc6-dev git ca-certificates \
    && rm -rf /var/lib/apt/lists/*
RUN git clone --quiet --filter=blob:none --no-checkout https://github.com/mm2/Little-CMS /lcms2 && cd /lcms2 \
    && git sparse-checkout init --no-cone && git sparse-checkout set /src/ /include/ /testbed/ /COPYING \
    && git checkout --quiet --detach 924a020d09bfe468c665467caf24aadeb41ff77c \
    && git clone --quiet --filter=blob:none --no-checkout https://github.com/saucecontrol/Compact-ICC-Profiles /compact && cd /compact \
    && git checkout --quiet --detach bdd84663061bc4ae95ca70decff54f581e27f702 \
    && mkdir /corpus && cp /lcms2/testbed/*.icc /compact/profiles/*.icc /corpus/ && ls /corpus | wc -l
# off: the reference. default: the compiler's contraction. asan, msan: AddressSanitizer,
# MemorySanitizer (clang). zero: variables that C leaves unset are 0.
RUN apt-get update && apt-get install -y --no-install-recommends clang libclang-rt-14-dev && rm -rf /var/lib/apt/lists/* \
    && mkdir /b && cd /b && for v in off default asan msan zero; do \
      cc="gcc -O2 -fno-strict-aliasing"; \
      case $v in \
        off) f="-ffp-contract=off" ;; \
        default) f= ;; \
        asan) f="-ffp-contract=off -fsanitize=address -fno-omit-frame-pointer" ;; \
        msan) cc="clang -O1 -g -fno-inline"; f="-ffp-contract=off -fsanitize=memory -fsanitize-memory-track-origins=2 -fno-omit-frame-pointer" ;; \
        zero) f="-ffp-contract=off -ftrivial-auto-var-init=zero" ;; \
      esac; \
      mkdir $v && (cd $v && for c in /lcms2/src/*.c; do echo "$c"; done | xargs -P 8 -n 1 $cc $f -I/lcms2/include -c) \
        && ar rcs $v.a $v/*.o || exit 1; \
    done
COPY tests/parity/c /c
RUN cd /usr/local/bin && gcc -O2 -Wall -Wextra -o lcms-gen /c/gen.c -lm \
    && gcc -O2 -Wall -I/lcms2/include -o lcms-oracle-c /c/oracle.c /b/off.a -lm -lpthread \
    && gcc -O2 -Wall -I/lcms2/include -o lcms-oracle-c-default /c/oracle.c /b/default.a -lm -lpthread \
    && gcc -O2 -Wall -I/lcms2/include -o lcms-oracle-c-zero /c/oracle.c /b/zero.a -lm -lpthread \
    && gcc -O2 -fsanitize=address -I/lcms2/include -o lcms-oracle-c-asan /c/oracle.c /b/asan.a -lm -lpthread \
    && clang -O1 -g -fsanitize=memory -fsanitize-memory-track-origins=2 -I/lcms2/include -o lcms-oracle-c-msan /c/oracle.c /b/msan.a -lm -lpthread \
    && gcc -O2 -Wall -I/lcms2/include -o lcms-bench-c /c/bench.c /b/default.a -lm -lpthread \
    && mkdir /b/shim && gcc -O2 -Wall -I/lcms2/include -c -o /b/shim/shim.o /c/shim.c && ar rcs /b/shim/liblcms2shim.a /b/shim/shim.o /b/zero/*.o

# The gate (tests/parity/run.sh), native on each architecture. The stage does not fail on a
# difference: the report is the build output, and the workflow fails on its status file.
FROM toolchain AS parity-tools
RUN apt-get update && apt-get install -y --no-install-recommends libasan8 llvm && rm -rf /var/lib/apt/lists/*
ENV MSAN_SYMBOLIZER_PATH=/usr/bin/llvm-symbolizer

# Cache warm-up (ci-cache.yml): the parity layers that do not change with each commit.
FROM parity-tools AS warm-parity
COPY --from=c-oracle /usr/local/bin/ /usr/local/bin/

FROM parity-tools AS parity
COPY . .
COPY --from=c-oracle /usr/local/bin/ /usr/local/bin/
COPY --from=c-oracle /corpus /corpus
RUN cargo build --locked --release --example oracle && cp target/release/examples/oracle /usr/local/bin/lcms-oracle
ARG PART=sample
ARG SHARD=1
ARG SHARDS=1
RUN mkdir -p /report && { sh tests/parity/run.sh $PART /report $SHARD $SHARDS; echo $? > /report/status; }

FROM scratch AS parity-report
COPY --from=parity /report /

# Benchmark (bench.yml): one container, so the ratio compares the same machine. BENCH_RUN changes
# per run, so a cache hit does not reuse an old timing. In A/B mode the workflow puts the base
# source into base/.
FROM src AS bench
COPY --from=c-oracle /usr/local/bin/lcms-gen /usr/local/bin/lcms-bench-c /usr/local/bin/
RUN cargo build --locked --release --example bench && cp target/release/examples/bench /usr/local/bin/lcms-bench-rust
RUN if [ -d base ]; then cp examples/bench.rs base/examples/bench.rs && cd base \
      && cargo build --locked --release --example bench && cp target/release/examples/bench /usr/local/bin/lcms-bench-base; fi
ARG BENCH_RUN=0
RUN echo "run $BENCH_RUN" && sh tests/parity/bench.sh /report

FROM scratch AS bench-report
COPY --from=bench /report /

# Fuzzing (fuzz.yml): nightly and cargo-fuzz, with the targets built into the image (with
# AddressSanitizer, the cargo-fuzz default). The workflow runs it with `docker create` + `docker start`,
# so a build cache hit cannot skip the fuzzing.
FROM toolchain AS fuzz-tools
RUN rustup toolchain install nightly-2026-11-15 --profile minimal \
    && cargo install cargo-fuzz --locked --version 0.13.1

# Seeds: the small synthetic and public profiles, with the targets' two option bytes in front.
# `differential` links the C library (the `zero` build) that only this image has.
FROM fuzz-tools AS fuzz
COPY --from=c-oracle /usr/local/bin/lcms-gen /usr/local/bin/
COPY --from=c-oracle /corpus /corpus
COPY --from=c-oracle /b/shim /shim
ENV LCMS2SHIM_DIR=/shim
COPY . .
RUN mkdir -p /synth tests/fuzz/seeds && lcms-gen synth /synth && find /synth /corpus -name '*.icc' -size -24k | while read -r f; do \
      { printf '\0\0'; cat "$f"; } > "tests/fuzz/seeds/$(basename "$f")"; done; ls tests/fuzz/seeds | wc -l
RUN cargo +nightly-2026-11-15 fuzz build --fuzz-dir tests/fuzz --features oracle
