#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Cloud AOT Pre-Compilation Engine for VeraDroid (0s local dex2oat on 512 MB Kindles).
# Subcommands: package | harvest | serve | verify
set -eu

usage() {
    cat <<'USG'
Usage:
  cloud-aot.sh package --pkg <pkg> --apk <base.apk> --boot-art <boot.art> \
      --odex <base.odex> --art <base.art> --out-dir <dir> --base-url <url> \
      [--install-dir 1|2] [--tag <tag>] [--index <aot-index.json>]
  cloud-aot.sh harvest --pkg <pkg> --ssh-cmd <cmd> --out-dir <dir> --base-url <url> \
      [--filter speed|space|speed-profile] [--index <aot-index.json>]
  cloud-aot.sh serve --dir <dir> [--port 8788]
  cloud-aot.sh verify --index <aot-index.json> --dir <dir>
USG
    exit 2
}

sha256_lower() {
    sha256sum "$1" | awk '{print tolower($1); exit}'
}

odex_filter() {
    dd if="$1" bs=4096 count=4 2>/dev/null | tr '\0' '\n' 2>/dev/null | sed -n '/^compiler-filter$/{n;p;q;}'
}

cmd_package() {
    pkg="" apk="" boot_art="" odex="" art="" out_dir="" base_url="" install_dir=1 tag="" index=""
    while [ $# -gt 0 ]; do
        case "$1" in
            --pkg) pkg=$2; shift 2 ;;
            --apk) apk=$2; shift 2 ;;
            --boot-art) boot_art=$2; shift 2 ;;
            --odex) odex=$2; shift 2 ;;
            --art) art=$2; shift 2 ;;
            --out-dir) out_dir=$2; shift 2 ;;
            --base-url) base_url=${2%/}; shift 2 ;;
            --install-dir) install_dir=$2; shift 2 ;;
            --tag) tag=$2; shift 2 ;;
            --index) index=$2; shift 2 ;;
            *) echo "Unknown arg: $1" >&2; usage ;;
        esac
    done
    [ -n "$pkg" ] && [ -r "$apk" ] && [ -r "$boot_art" ] && [ -s "$odex" ] && [ -s "$art" ] && [ -n "$out_dir" ] && [ -n "$base_url" ] || usage
    case "$install_dir" in 1|2) ;; *) echo "install-dir must be 1 or 2" >&2; exit 2 ;; esac
    [ -n "$tag" ] || tag=$pkg
    [ -n "$index" ] || index="$out_dir/aot-index.json"

    mkdir -p "$out_dir"
    apk_sha=$(sha256_lower "$apk")
    boot_sha=$(sha256_lower "$boot_art")
    odex_sz=$(wc -c < "$odex" | tr -d ' ')
    art_sz=$(wc -c < "$art" | tr -d ' ')
    flt=$(odex_filter "$odex" || true)
    [ -n "$flt" ] || flt="unknown"

    suffix=""; [ "$install_dir" = 2 ] && suffix="-d2"
    tar_name="${tag}${suffix}.tar.gz"
    tar_path="$out_dir/$tar_name"
    url="${base_url}/${tar_name}"

    stage=$(mktemp -d)
    trap 'rm -rf "$stage"' EXIT
    cp -f "$odex" "$stage/base.odex"
    cp -f "$art" "$stage/base.art"
    cat > "$stage/meta.txt" <<META
pkg=$pkg
install_dir=$install_dir
compiler_filter=$flt
apk_sha256=$apk_sha
boot_art_sha256=$boot_sha
odex_size=$odex_sz
art_size=$art_sz
META
    tar -czf "$tar_path.tmp" -C "$stage" base.odex base.art meta.txt
    mv -f "$tar_path.tmp" "$tar_path"
    tar_sha=$(sha256_lower "$tar_path")
    rm -rf "$stage"
    trap - EXIT

    python3 - "$index" "$pkg" "$apk_sha" "$boot_sha" "$install_dir" "$url" "$tar_sha" "$odex_sz" "$art_sz" "$tag" <<'PY'
import json, os, sys
idx_path, pkg, apk_sha, boot_sha, dn, url, tar_sha, odex_sz, art_sz, tag = sys.argv[1:11]
dn = int(dn)
odex_sz, art_sz = int(odex_sz), int(art_sz)
items = []
if os.path.exists(idx_path):
    with open(idx_path, "r", encoding="utf-8") as f:
        data = json.load(f)
        items = data if isinstance(data, list) else data.get("apps", [])

entry = None
for it in items:
    if it.get("pkg") == pkg and it.get("apk_sha256") == apk_sha and it.get("bootart_sha256") == boot_sha:
        entry = it
        break
if entry is None:
    entry = {"pkg": pkg, "apk_sha256": apk_sha, "bootart_sha256": boot_sha, "tag": tag}
    items.append(entry)

if dn == 1:
    entry["url"] = url
    entry["sha256"] = tar_sha
    entry["odex_size"] = odex_sz
    entry["art_size"] = art_sz
else:
    entry["url_d2"] = url
    entry["sha256_d2"] = tar_sha
    entry.setdefault("odex_size", odex_sz)
    entry.setdefault("art_size", art_sz)

tmp = idx_path + ".tmp"
with open(tmp, "w", encoding="utf-8") as f:
    json.dump({"apps": items}, f, indent=2)
    f.write("\n")
os.replace(tmp, idx_path)
PY
    echo "packaged $tar_name (filter=$flt, odex=${odex_sz}B, sha256=$tar_sha)"
}

cmd_harvest() {
    pkg="" ssh_cmd="" out_dir="" base_url="" flt="speed" index=""
    while [ $# -gt 0 ]; do
        case "$1" in
            --pkg) pkg=$2; shift 2 ;;
            --ssh-cmd) ssh_cmd=$2; shift 2 ;;
            --out-dir) out_dir=$2; shift 2 ;;
            --base-url) base_url=${2%/}; shift 2 ;;
            --filter) flt=$2; shift 2 ;;
            --index) index=$2; shift 2 ;;
            *) echo "Unknown arg: $1" >&2; usage ;;
        esac
    done
    [ -n "$pkg" ] && [ -n "$ssh_cmd" ] && [ -n "$out_dir" ] && [ -n "$base_url" ] || usage
    [ -n "$index" ] || index="$out_dir/aot-index.json"

    work=$(mktemp -d)
    trap 'rm -rf "$work"' EXIT
    $ssh_cmd "sh /mnt/base-us/veradroid/boot/ashell.sh 'am force-stop $pkg; cmd package compile -m $flt -f $pkg'"
    info=$($ssh_cmd "for d in /mnt/base-us/system/veradroid/data/app/${pkg}-*; do [ -f \"\$d/base.apk\" ] && echo \"\$d\"; done | head -n 1")
    [ -n "$info" ] || { echo "Package $pkg not found on target" >&2; exit 1; }
    case "$info" in *-1) dn=1 ;; *-2) dn=2 ;; *) echo "Unsupported dir $info" >&2; exit 1 ;; esac

    $ssh_cmd "cat /mnt/base-us/system/veradroid/rootfs/system/framework/arm/boot.art" > "$work/boot.art"
    $ssh_cmd "cat '$info/base.apk'" > "$work/base.apk"
    $ssh_cmd "cat '$info/oat/arm/base.odex'" > "$work/base.odex"
    $ssh_cmd "cat '$info/oat/arm/base.art'" > "$work/base.art"

    cmd_package --pkg "$pkg" --apk "$work/base.apk" --boot-art "$work/boot.art" \
        --odex "$work/base.odex" --art "$work/base.art" --out-dir "$out_dir" \
        --base-url "$base_url" --install-dir "$dn" --index "$index"
}

cmd_serve() {
    dir="" port=8788
    while [ $# -gt 0 ]; do
        case "$1" in
            --dir) dir=$2; shift 2 ;;
            --port) port=$2; shift 2 ;;
            *) echo "Unknown arg: $1" >&2; usage ;;
        esac
    done
    [ -d "$dir" ] || usage
    echo "Serving Cloud AOT repo at http://0.0.0.0:$port/aot-index.json"
    exec python3 -m http.server "$port" --directory "$dir"
}

cmd_verify() {
    index="" dir=""
    while [ $# -gt 0 ]; do
        case "$1" in
            --index) index=$2; shift 2 ;;
            --dir) dir=$2; shift 2 ;;
            *) echo "Unknown arg: $1" >&2; usage ;;
        esac
    done
    [ -r "$index" ] && [ -d "$dir" ] || usage
    python3 - "$index" "$dir" <<'PY'
import hashlib, json, os, sys, tarfile
idx_path, root = sys.argv[1:3]
with open(idx_path, "r", encoding="utf-8") as f:
    data = json.load(f)
items = data if isinstance(data, list) else data.get("apps", [])
assert items, "Empty aot-index.json"
for it in items:
    pkg = it["pkg"]
    apk_sha = it["apk_sha256"].lower()
    boot_sha = it["bootart_sha256"].lower()
    checks = []
    if it.get("url"):
        checks.append((it["url"], it["sha256"].lower(), "1"))
    if it.get("url_d2"):
        checks.append((it["url_d2"], it["sha256_d2"].lower(), "2"))
    assert checks, f"{pkg}: no url or url_d2"
    for url, want_sha, dn in checks:
        fname = os.path.basename(url.split("?", 1)[0])
        fpath = os.path.join(root, fname)
        assert os.path.isfile(fpath), f"Missing tarball: {fpath}"
        got_sha = hashlib.sha256(open(fpath, "rb").read()).hexdigest().lower()
        assert got_sha == want_sha, f"{fname}: sha256 mismatch {got_sha} != {want_sha}"
        with tarfile.open(fpath, "r:gz") as tf:
            names = tf.getnames()
            for req in ("base.odex", "base.art", "meta.txt"):
                assert req in names, f"{fname}: missing {req}"
            meta = dict(line.split("=", 1) for line in tf.extractfile("meta.txt").read().decode().splitlines() if "=" in line)
            assert meta.get("apk_sha256", "").lower() == apk_sha, f"{fname}: meta apk_sha256 mismatch"
            assert meta.get("boot_art_sha256", "").lower() == boot_sha, f"{fname}: meta boot_art_sha256 mismatch"
print(f"verified {len(items)} index entries")
PY
}

sub=${1:-}; [ $# -gt 0 ] && shift || usage
case "$sub" in
    package) cmd_package "$@" ;;
    harvest) cmd_harvest "$@" ;;
    serve)   cmd_serve "$@" ;;
    verify)  cmd_verify "$@" ;;
    *) usage ;;
esac
