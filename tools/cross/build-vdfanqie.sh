#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Build vdfanqie (Rust zero-jank & appslim adaptation engine for Fanqie 5.6.3.32).
# Usage:
#   sh tools/cross/build-vdfanqie.sh [--host | --arm] [<out_dir>]
set -eu

MODE="${1:---host}"
OUT="${2:-/root/veradroid/tools/vdfanqie/dist}"
MANIFEST="/root/veradroid/tools/vdfanqie/Cargo.toml"

mkdir -p "$OUT"

case "$MODE" in
    --host)
        cargo build --release --manifest-path "$MANIFEST"
        cp -f /root/veradroid/tools/vdfanqie/target/release/vdfanqie "$OUT/vdfanqie"
        chmod 755 "$OUT/vdfanqie"
        echo "built host binary: $OUT/vdfanqie"
        ;;
    --arm)
        if command -v arm-linux-gnueabihf-gcc >/dev/null 2>&1; then
            CARGO_TARGET_ARMV7_UNKNOWN_LINUX_GNUEABIHF_LINKER=arm-linux-gnueabihf-gcc \
                cargo build --release --target armv7-unknown-linux-gnueabihf --manifest-path "$MANIFEST"
            cp -f /root/veradroid/tools/vdfanqie/target/armv7-unknown-linux-gnueabihf/release/vdfanqie "$OUT/vdfanqie"
            arm-linux-gnueabihf-strip "$OUT/vdfanqie" 2>/dev/null || true
            chmod 755 "$OUT/vdfanqie"
            echo "built armv7 binary: $OUT/vdfanqie"
        elif command -v docker >/dev/null 2>&1; then
            echo "error: arm-linux-gnueabihf-gcc not found in PATH; mount /root/veradroid/tools/vdfanqie into vdcross-legacy with cargo/rustup" >&2
            exit 1
        else
            echo "error: arm-linux-gnueabihf-gcc not installed in WSL2; install gcc-arm-linux-gnueabihf to cross-compile for Kindle ARMv7" >&2
            exit 1
        fi
        ;;
    *)
        echo "Usage: $0 [--host | --arm] [<out_dir>]" >&2
        exit 1
        ;;
esac
