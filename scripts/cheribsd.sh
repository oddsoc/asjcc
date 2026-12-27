# Starts programs on CheriBSD, for the scripts which source this. They need these:
#
#   CHERIBSD  where CheriBSD was installed for riscv64y-purecap, with its headers,
#             libraries and kernel
#   OPENSBI   the firmware for it
#
# These can be set too:
#
#   CC        the compiler to test, instead of a release build of asjcc
#   MAKEFS    CheriBSD's makefs, if it isn't in the PATH
#   TIMEOUT   how many seconds to wait
#
# The versions of clang, lld and QEMU for CHERI's RVY extension have to be in the
# PATH. Programs are put on a disk which only has what's needed to run them, and
# CheriBSD is started from that, so nothing else is changed.

source "$(dirname "${BASH_SOURCE[0]}")/common.sh"

MAKEFS=${MAKEFS:-makefs}

if [ ! -f "$CHERIBSD/boot/kernel/kernel" ] || [ ! -f "$OPENSBI" ]; then
    echo "CHERIBSD and OPENSBI have to be set, which scripts/cheribsd.sh explains" >&2
    exit 1
fi
for tool in "$MAKEFS" clang ld.lld qemu-system-riscv64y; do
    if ! command -v "$tool" >/dev/null; then
        echo "$tool isn't installed" >&2
        exit 1
    fi
done
choose_compiler

# compile [<option>...] <file>...
compile() {
    $CC --target=riscv64y-unknown-freebsd --sysroot="$CHERIBSD" "$@"
}

# Makes <dir>/root, with enough of CheriBSD to start it.
make_root() {
    local root=$1/root
    mkdir -p "$root"/{bin,dev,etc,lib,libexec,root,sbin,tests,tmp,usr/lib}
    cp "$CHERIBSD"/bin/sh "$root/bin"
    cp "$CHERIBSD"/sbin/{init,mount,reboot} "$root/sbin"
    cp "$CHERIBSD"/libexec/ld-elf*.so.1 "$root/libexec"
    cp "$CHERIBSD"/lib/lib{c,m,sys,thr,edit,tinfow,ncursesw,util,xo,gcc_s}.so.* \
        "$root/lib" 2>/dev/null
    ln -s reboot "$root/sbin/halt"
    echo '/dev/vtbd0 / ufs rw 1 1' > "$root/etc/fstab"
    echo 'root::0:0::0:0:root:/root:/bin/sh' > "$root/etc/master.passwd"
}

# Makes a disk from <dir>/root, which runs the script in stdin once it's started.
make_disk() {
    local dir=$1
    {
        echo '/sbin/mount -u -o rw /'
        echo 'ulimit -c 0'
        echo 'export HOME=/root PATH=/bin:/sbin'
        cat
    } > "$dir/root/etc/rc"
    "$MAKEFS" -t ffs -o version=2 -b 40% -f 1000 -B le "$dir/root.img" \
        "$dir/root" > "$dir/makefs.log" 2>&1 || { cat "$dir/makefs.log"; return 1; }
}

# Starts CheriBSD with <dir>'s disk and some megabytes of memory. What it prints
# goes in <dir>/console.log. This replaces the shell, so has to be in a subshell.
start_cheribsd() {
    local dir=$1 memory=$2
    exec timeout "$TIMEOUT" qemu-system-riscv64y -M virt \
        -cpu rv64,Svyrg=true,Zylg=true -m "$memory" -nographic -bios "$OPENSBI" \
        -kernel "$CHERIBSD/boot/kernel/kernel" \
        -drive if=none,file="$dir/root.img",id=drv,format=raw \
        -device virtio-blk-device,drive=drv -no-reboot \
        < /dev/null > "$dir/console.log" 2>&1
}
