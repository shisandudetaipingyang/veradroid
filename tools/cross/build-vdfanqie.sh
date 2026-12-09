#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Build vdfanqie (daemon/CLI) + libvdfanqie_shim.so (LD_PRELOAD shim) for Fanqie 5.6.3.32.
# Usage:
#   sh tools/cross/build-vdfanqie.sh [--host | --arm] [<out_dir>]
# Environment (for --arm Bionic shim):
#   BIONIC_SYSROOT  Path to Android rootfs containing system/lib/{libc,libdl,liblog,libm}.so
set -eu

MODE="${1:---host}"
OUT="${2:-/root/veradroid/tools/vdfanqie/dist}"
MANIFEST="/root/veradroid/tools/vdfanqie/Cargo.toml"

mkdir -p "$OUT"

case "$MODE" in
    --host)
        cargo build --release --workspace --manifest-path "$MANIFEST"
        cp -f /root/veradroid/tools/vdfanqie/target/release/vdfanqie "$OUT/vdfanqie"
        cp -f /root/veradroid/tools/vdfanqie/target/release/libvdfanqie_shim.so "$OUT/libvdfanqie_shim.so"
        chmod 755 "$OUT/vdfanqie" "$OUT/libvdfanqie_shim.so"
        echo "built host artifacts: $OUT/vdfanqie, $OUT/libvdfanqie_shim.so"
        ;;
    --arm)
        if ! command -v arm-linux-gnueabihf-gcc >/dev/null 2>&1; then
            echo "error: arm-linux-gnueabihf-gcc not installed in WSL2; install gcc-arm-linux-gnueabihf to cross-compile for Kindle ARMv7" >&2
            exit 1
        fi
        RUSTFLAGS="-C linker=arm-linux-gnueabihf-gcc -C target-feature=+crt-static" \
            cargo build --release --target armv7-unknown-linux-musleabihf --bin vdfanqie --manifest-path "$MANIFEST"
        cp -f /root/veradroid/tools/vdfanqie/target/armv7-unknown-linux-musleabihf/release/vdfanqie "$OUT/vdfanqie"
        arm-linux-gnueabihf-strip "$OUT/vdfanqie" 2>/dev/null || true
        chmod 755 "$OUT/vdfanqie"

        if [ -n "${BIONIC_SYSROOT:-}" ] && [ -f "$BIONIC_SYSROOT/system/lib/libc.so" ]; then
            LD_WRAP=$(mktemp /tmp/vdfanqie-bionic-ld.XXXXXX.sh)
            trap 'rm -f "$LD_WRAP"' EXIT INT TERM
            cat >"$LD_WRAP" <<WRAP
#!/bin/sh
exec arm-linux-gnueabihf-gcc -nostdlib --sysroot="$BIONIC_SYSROOT" -L"$BIONIC_SYSROOT/system/lib" -Wl,-soname,libvdfanqie_shim.so \
    \$(for a in "\$@"; do case "\$a" in -lunwind) ;; *) printf '%s\n' "\$a" ;; esac; done)
WRAP
            chmod 755 "$LD_WRAP"
            CARGO_TARGET_ARMV7_LINUX_ANDROIDEABI_LINKER="$LD_WRAP" \
                cargo build --release -p vdfanqie-shim --target armv7-linux-androideabi --manifest-path "$MANIFEST"
            cp -f /root/veradroid/tools/vdfanqie/target/armv7-linux-androideabi/release/libvdfanqie_shim.so "$OUT/libvdfanqie_shim.so"
            arm-linux-gnueabihf-strip "$OUT/libvdfanqie_shim.so" 2>/dev/null || true
            chmod 755 "$OUT/libvdfanqie_shim.so"
            rm -f "$LD_WRAP"
            trap - EXIT INT TERM
            echo "built armv7 static musl + bionic shim: $OUT/vdfanqie, $OUT/libvdfanqie_shim.so"
        else
            echo "warn: BIONIC_SYSROOT not set (or missing system/lib/libc.so); skipped Android Bionic libvdfanqie_shim.so" >&2
            echo "built armv7 static musl binary: $OUT/vdfanqie"
        fi
        ;;
    *)
        echo "Usage: $0 [--host | --arm] [<out_dir>]" >&2
        exit 1
        ;;
esac
