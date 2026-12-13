#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Run as root on Linux. Only mount inside a disposable private namespace.
set -eu
T=$(mktemp -d)
trap 'rm -rf "$T"' EXIT
export SYS=$T/sys R=$T/root
app=data/data/com.dragon.read
mkdir -p "$SYS/$app" "$R/data"
chown 10123:10124 "$SYS/$app"
script=host/pw6/boot/lib/container.sh
grep -A1 'mount --bind $SYS/data $R/data' "$script" | grep -qx '        fanqie_tmpfs_guard'
unshare -m --propagation private sh -eu <<'NS'
VD=host/pw6
. host/pw6/boot/lib/container.sh
mount --bind "$SYS/data" "$R/data"
mount -o remount,bind,nosuid,nodev,noatime "$R/data"
fanqie_tmpfs_guard
fanqie_tmpfs_guard
base=$R/data/data/com.dragon.read
for rel in files/npth files/applog cache/ttnet cache/gecko; do
    dir=$base/$rel
    [ "$(stat -c %u:%g "$dir")" = 10123:10124 ]
    awk -v d="$dir" '$2==d && $3=="tmpfs"{n++} END{exit n!=1}' /proc/mounts
    touch "$dir/probe"
    [ ! -e "$SYS/data/data/com.dragon.read/$rel/probe" ]
done
NS
if grep -F " $T/" /proc/mounts; then exit 1; fi
[ -z "$(find "$SYS" -name probe)" ]
echo "fanqie-tmpfs-test: ok"
