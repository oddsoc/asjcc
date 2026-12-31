# What asjcc's tests need. asjcc itself isn't in here, so has to be mounted at
# /asjcc. scripts/docker.sh does all of this.
#
# The tools for CHERI have to be built from source, which takes hours, so they're
# only in the last stage. The first one, tests, has everything else.

FROM ubuntu:26.04 AS tests

RUN apt-get update \
    && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
        ca-certificates cmake curl file g++ gcc gdb gdb-multiarch git libc6-dev m4 make perl \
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

# Builds the versions of LLVM, QEMU, OpenSBI and CheriBSD which are for CHERI's RVY
# extension. The branches they come from change, so these are exact commits which
# are known to work together.
FROM ubuntu:26.04 AS cheri-build

RUN apt-get update \
    && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
        autoconf automake bc bison ca-certificates clang cmake \
        device-tree-compiler file flex g++ gcc git \
        libarchive-dev libarchive-tools libattr1-dev libbz2-dev libcap-ng-dev \
        libexpat1-dev libglib2.0-dev libgmp-dev libpixman-1-dev libslirp-dev \
        libssl-dev libtool lld llvm m4 make ninja-build patch perl pkg-config \
        python3 python3-venv texinfo time tzdata xz-utils zlib1g-dev \
    && rm -rf /var/lib/apt/lists/*

# fetch <directory> <repository> <branch> <commit>
COPY --chmod=755 <<'SCRIPT' /usr/local/bin/fetch
#!/bin/sh -e
git init -q "/src/$1"
cd "/src/$1"
git remote add origin "https://github.com/$2.git"
git fetch -q --depth 1 origin "$4"
git checkout -q -B "$3" FETCH_HEAD
SCRIPT

# Each job can need a couple of gigabytes.
COPY --chmod=755 <<'SCRIPT' /usr/local/bin/build
#!/bin/sh -e
jobs=$(awk -v max="$(nproc)" '/^MemAvailable/ {
    n = int($2 / 2000000); print (n < 1 ? 1 : (n > max ? max : n)) }' /proc/meminfo)
exec /src/cheribuild/cheribuild.py --source-root /src --build-root /build \
    --output-root /out --skip-update --force --allow-running-as-root -j "$jobs" "$@"
SCRIPT

RUN fetch cheribuild CTSRD-CHERI/cheribuild main \
    c7cc57c3c40259d491c8682cc4f332762dcce164

RUN fetch rvy-llvm-project Capabilities-Limited/cheri-alliance-llvm-project \
        rvy-0910-wip d7b9616b87e2c5a605a5cb3241d269f136a4a485 \
    && build rvy-llvm --rvy-llvm/no-assertions \
        '--rvy-llvm/cmake-options=-DLLVM_TARGETS_TO_BUILD=RISCV;X86' \
    && rm -rf /build/* /src/rvy-llvm-project

# QEMU needs Python's distutils, which is now part of setuptools. This is after LLVM
# so that changing it doesn't mean building LLVM again.
RUN apt-get update \
    && apt-get install -y --no-install-recommends python3-setuptools \
    && rm -rf /var/lib/apt/lists/* \
    && python3 -c 'import distutils'

# cheribuild makes discarding a const an error, but this version of QEMU does that
# with newer versions of the C library, where strstr can return a pointer to const.
RUN fetch rvy-qemu Capabilities-Limited/cheri-alliance-qemu \
        user/qwattash/rvfi-fixes-0910 fdd6533816283a05d05ce6ecaaef743995827c31 \
    && build rvy-qemu --rvy-qemu/targets=riscv64y-softmmu --rvy-qemu/no-use-lto \
        --rvy-qemu/no-use-smbd \
        --rvy-qemu/configure-options=--extra-cflags=-Wno-error=incompatible-pointer-types-discards-qualifiers \
    && rm -rf /build/* /src/rvy-qemu

RUN fetch cheri-alliance-opensbi Capabilities-Limited/cheri-alliance-opensbi \
        cheri-rvy-0910-toooba-fixes 03d9696f100369e8aca2eef65b24d137d3e43ab9 \
    && build rvy-opensbi-baremetal-riscv64y-purecap \
    && rm -rf /build/*

# The tools it builds to run here have the same problem as QEMU. The build options leave
# out parts the tests don't use, and the first two provide a header which libc needs even
# without Kerberos. cheribuild also looks for the source of the usual
# version, but doesn't build it.
RUN fetch cheribsd-rvy CTSRD-CHERI/cheribsd cheri-rv64y-0910 \
        bfaee654f98b2b68ffe550434c1153e8ac972712 \
    && git init -q /src/cheribsd \
    && sed -i '/-Werror=incompatible-pointer-types-discards-qualifiers/d' \
        /src/cheribsd-rvy/tools/build/mk/Makefile.boot \
    && build cheribsd-riscv64y-purecap \
        --cheribsd-riscv64y-purecap/minimal \
        --cheribsd-riscv64y-purecap/no-build-tests \
        --cheribsd-riscv64y-purecap/no-debug-info \
        --cheribsd-riscv64y-purecap/no-debug-files \
        --cheribsd-riscv64y-purecap/no-build-lib32 \
        --cheribsd-riscv64y-purecap/no-build-alternate-abi-kernels \
        "--cheribsd-riscv64y-purecap/build-options=-DWITH_GSSAPI -DWITHOUT_MITKRB5 \
            -DWITHOUT_BHYVE \
            -DWITHOUT_BLUETOOTH -DWITHOUT_CTF -DWITHOUT_DTRACE -DWITHOUT_GAMES \
            -DWITHOUT_GDB -DWITHOUT_NTP -DWITHOUT_RESCUE -DWITHOUT_UNBOUND \
            -DWITHOUT_WIRELESS"

# What the tests use from all of that.
RUN mkdir -p /opt/cheri/bin /opt/cheri/lib /opt/cheri/sqlite /opt/cheri/cheribsd/usr \
    && cd /out/rvy-sdk \
    && cp -L bin/clang bin/ld.lld bin/qemu-system-riscv64y /opt/cheri/bin \
    && cp "$(find /build -path '*/legacy/bin/makefs')" /opt/cheri/bin \
    && strip /opt/cheri/bin/* \
    && cp -r lib/clang /opt/cheri/lib \
    && cp share/qemu/opensbi-riscv64y-generic-fw_jump.bin /opt/cheri/opensbi.bin \
    && cp /src/cheribsd-rvy/contrib/sqlite3/sqlite3.[ch] /opt/cheri/sqlite \
    && cd /out/rootfs-riscv64y-purecap \
    && cp -r --parents bin boot/kernel/kernel lib libexec sbin usr/include usr/lib \
        /opt/cheri/cheribsd \
    && chmod -R a+rX /opt/cheri

# The functions for long doubles and complex numbers, for the tests which run without an
# operating system.
RUN mkdir /build/builtins && cd /src/cheribsd-rvy/contrib/llvm-project/compiler-rt/lib/builtins \
    && for name in addtf3 comparetf2 divdc3 divsc3 divtc3 divtf3 extenddftf2 extendsftf2 \
        fixtfdi fixtfsi fixunstfdi fixunstfsi floatditf floatsitf floatunditf floatunsitf \
        fp_mode muldc3 mulsc3 multc3 multf3 subtf3 trunctfdf2 trunctfsf2; do \
        /opt/cheri/bin/clang --target=riscv64-none-elf -march=rv64y0p910mafdc \
            -menable-experimental-extensions -mabi=l64pc128d -mcmodel=medany -O2 \
            -ffreestanding -w -c -o /build/builtins/$name.o $name.c || exit 1; \
    done \
    && /out/rvy-sdk/bin/llvm-ar rcs /opt/cheri/libbuiltins.a /build/builtins/*.o \
    && chmod a+r /opt/cheri/libbuiltins.a

# Everything.
FROM tests AS cheri

RUN apt-get update \
    && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
        libattr1 libcap-ng0 libglib2.0-0t64 libpixman-1-0 libslirp0 zlib1g \
    && rm -rf /var/lib/apt/lists/*

COPY --from=cheri-build /opt/cheri /opt/cheri
ENV PATH="/opt/cheri/bin:$PATH" CHERIBSD=/opt/cheri/cheribsd \
    OPENSBI=/opt/cheri/opensbi.bin SQLITE=/opt/cheri/sqlite \
    PURECAP_LIBS=/opt/cheri/libbuiltins.a

# This finds out now if a library is missing.
RUN clang --version && ld.lld --version && qemu-system-riscv64y --version \
    && ! ldd /opt/cheri/bin/* | grep 'not found'
