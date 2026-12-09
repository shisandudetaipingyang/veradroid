#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Mechanical enforcement of repo agent/contributor rules (SPDX, POSIX sh, 3-host parity, no system-partition writes, zero-warning Rust tests).
set -eu

ROOT=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
cd "$ROOT"

fail() { echo "FAIL: $*" >&2; exit 1; }

# 1. SPDX header check on vdfanqie Rust files, build script, and this lint script
for f in tools/vdfanqie/src/*.rs tools/vdfanqie/shim/src/*.rs tools/vdfanqie/tests/*.rs tools/cross/build-vdfanqie.sh tests/agent-rules-lint.sh; do
    [ -f "$f" ] || continue
    head -n 3 "$f" | grep -q "SPDX-License-Identifier:" || fail "missing SPDX header in $f"
done

# 2. POSIX sh syntax check (sh -n) on modified host scripts & build/lint scripts
for h in pw6 k49 legacy; do
    for s in veradroid.sh stop.sh lib/watchdog.sh lib/container.sh lib/appslim.sh; do
        sh -n "host/$h/boot/$s" || fail "sh -n failed on host/$h/boot/$s"
    done
done
sh -n tools/cross/build-vdfanqie.sh || fail "sh -n failed on tools/cross/build-vdfanqie.sh"
sh -n tests/agent-rules-lint.sh || fail "sh -n failed on tests/agent-rules-lint.sh"

# 3. 3-host byte-identity parity for appslim & appprofiles
for rel in boot/appslim.conf boot/lib/appslim.sh boot/appprofiles.conf; do
    cmp -s "host/pw6/$rel" "host/k49/$rel" || fail "host/k49/$rel differs from host/pw6/$rel"
    cmp -s "host/pw6/$rel" "host/legacy/$rel" || fail "host/legacy/$rel differs from host/pw6/$rel"
done

# 4. Forbidden Kindle system-partition / boot-partition writes in vdfanqie & appslim
if grep -rnE 'mmcblk0p1|/etc/upstart' tools/vdfanqie/src tools/vdfanqie/shim/src host/*/boot/lib/appslim.sh >/dev/null 2>&1; then
    fail "forbidden Kindle system/boot partition reference detected"
fi

# 5. Zero-warning Rust workspace test suite
RUSTFLAGS="-D warnings" cargo test --workspace --manifest-path tools/vdfanqie/Cargo.toml >/dev/null

# 6. Zero external crates in tools/vdfanqie (only local path dep `vdfanqie-shim` allowed)
if awk '/^\[dependencies\]/{f=1;next} /^\[/{f=0} f && /^[A-Za-z0-9_-]+ *=/ && $0 !~ /path *= *"shim"/{print; bad=1} END{exit bad}' tools/vdfanqie/Cargo.toml tools/vdfanqie/shim/Cargo.toml; then
    :
else
    fail "external crate dependency detected in tools/vdfanqie"
fi

echo "agent-rules-lint: ok"
