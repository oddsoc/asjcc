# What asjcc's tests need, other than the tools for CHERI. asjcc itself isn't in
# here, so has to be mounted at /asjcc. scripts/docker.sh does all of this.

FROM ubuntu:26.04

RUN apt-get update \
    && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
        ca-certificates cmake curl file g++ gcc gdb git libc6-dev m4 make perl \
        python3 rustup \
        gcc-riscv64-linux-gnu libc6-dev-riscv64-cross qemu-user \
    && rm -rf /var/lib/apt/lists/*

# The simd feature needs a nightly version.
ARG RUST_VERSION=nightly-2026-12-24
ENV RUSTUP_HOME=/opt/rustup
RUN rustup toolchain install "$RUST_VERSION" --profile minimal \
        --component clippy --component rustfmt \
    && rustup default "$RUST_VERSION"

# The tests from the book. These write what they compile next to the source, and
# could be run by anyone.
ARG BOOK_TESTS=ae12014d2dec14488f3f80d14df4b6d8e4634d7d
RUN git init -q /opt/book-tests \
    && cd /opt/book-tests \
    && git fetch -q --depth 1 \
        https://github.com/nlsandler/writing-a-c-compiler-tests "$BOOK_TESTS" \
    && git checkout -q FETCH_HEAD \
    && chmod -R a+rwX .
ENV PATH="/opt/book-tests:$PATH"

# Whoever runs this might not have a home directory in here. What cargo downloads
# is kept with everything else that's built.
ENV HOME=/tmp CARGO_HOME=/asjcc/target/cargo LANG=C.UTF-8
WORKDIR /asjcc
CMD ["bash"]
