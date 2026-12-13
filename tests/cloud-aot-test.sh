#!/bin/sh
# End-to-end & property tests for Cloud AOT pre-compilation (tools/cloud-aot.sh + aot_fetch_pkg in slim.sh).
set -e
cd "$(dirname "$0")/.." || exit 2
fail() { echo "FAIL: $*"; exit 1; }

sh -n tools/cloud-aot.sh || fail "syntax tools/cloud-aot.sh"
for h in pw6 k49 legacy; do
    sh -n "host/$h/boot/lib/slim.sh" || fail "syntax host/$h/boot/lib/slim.sh"
done
for h in k49 legacy; do
    cmp -s host/pw6/boot/lib/slim.sh "host/$h/boot/lib/slim.sh" || fail "slim.sh differs on $h"
done

T=$(mktemp -d) || exit 2
SRV_PID=""
trap ' [ -n "$SRV_PID" ] && kill "$SRV_PID" 2>/dev/null || true; rm -rf "$T"' EXIT

mkdir -p "$T/repo" "$T/src" "$T/r/system/framework/arm" "$T/sys/data/app" "$T/w" "$T/bin"

# Create synthetic boot.art, base.apk, base.art, and fake OAT header base.odex (with compiler-filter=speed)
printf 'BOOT_ART_IMAGE_V1' > "$T/r/system/framework/arm/boot.art"
printf 'MOMO_APK_PAYLOAD_5.6.15' > "$T/src/momo.apk"
printf 'LANGEASY_APK_PAYLOAD_5.11.10' > "$T/src/langeasy.apk"
printf 'UNLISTED_APK_PAYLOAD' > "$T/src/unlisted.apk"

make_odex() {
    # Embed null-delimited "compiler-filter\0speed\0" within first 4KB so odex_filter detects "speed"
    python3 -c '
import sys
hdr = b"oat\n088\x00" + b"\x00"*32 + b"compiler-filter\x00speed\x00" + (sys.argv[2].encode()*64)
open(sys.argv[1], "wb").write(hdr)
' "$1" "$2"
}
make_odex "$T/src/momo.odex" "MOMO_ODEX"
printf 'MOMO_ART' > "$T/src/momo.art"
make_odex "$T/src/langeasy.odex" "LANGEASY_ODEX"
printf 'LANGEASY_ART' > "$T/src/langeasy.art"

# Pick an ephemeral free port
PORT=$(python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1",0)); print(s.getsockname()[1]); s.close()')
BASE_URL="http://127.0.0.1:$PORT"

# Package momo (-1), momo (-2), and langeasy (-1)
sh tools/cloud-aot.sh package --pkg com.maimemo.android.momo --apk "$T/src/momo.apk" \
    --boot-art "$T/r/system/framework/arm/boot.art" --odex "$T/src/momo.odex" --art "$T/src/momo.art" \
    --out-dir "$T/repo" --base-url "$BASE_URL" --install-dir 1 --tag momo-5615 >/dev/null
sh tools/cloud-aot.sh package --pkg com.maimemo.android.momo --apk "$T/src/momo.apk" \
    --boot-art "$T/r/system/framework/arm/boot.art" --odex "$T/src/momo.odex" --art "$T/src/momo.art" \
    --out-dir "$T/repo" --base-url "$BASE_URL" --install-dir 2 --tag momo-5615 >/dev/null
sh tools/cloud-aot.sh package --pkg cn.com.langeasy.LangEasyLexis --apk "$T/src/langeasy.apk" \
    --boot-art "$T/r/system/framework/arm/boot.art" --odex "$T/src/langeasy.odex" --art "$T/src/langeasy.art" \
    --out-dir "$T/repo" --base-url "$BASE_URL" --install-dir 1 --tag langeasy-51110 >/dev/null

# Verify index and tarballs
sh tools/cloud-aot.sh verify --index "$T/repo/aot-index.json" --dir "$T/repo" >/dev/null

# Start local HTTP server
python3 -m http.server "$PORT" --bind 127.0.0.1 --directory "$T/repo" >/dev/null 2>&1 &
SRV_PID=$!
i=0; while ! curl -sf "$BASE_URL/aot-index.json" >/dev/null 2>&1; do
    i=$((i + 1)); [ "$i" -lt 30 ] || fail "HTTP server failed to start"
    sleep 0.1
done

# Wrapper for sha256sum to count calls on base.apk
REAL_SHA=$(command -v sha256sum)
cat > "$T/bin/sha256sum" <<SHW
#!/bin/sh
echo "\$*" >> "$T/sha_calls"
exec "$REAL_SHA" "\$@"
SHW
chmod +x "$T/bin/sha256sum"

run_aot() {
    PATH="$T/bin:$PATH" R="$T/r" SYS="$T/sys" W="$T/w" AOT_INDEX_URL="$BASE_URL/aot-index.json" \
    APP_AOT_CLOUD="${APP_AOT_CLOUD:-1}" sh -c '
        t() { echo "LOG $*"; }
        . host/pw6/boot/lib/slim.sh
        aot_fetch_pkg "'"$1"'"
    '
}

# T1: -1 exact match (momo)
mkdir -p "$T/sys/data/app/com.maimemo.android.momo-1"
cp "$T/src/momo.apk" "$T/sys/data/app/com.maimemo.android.momo-1/base.apk"
printf 'com.maimemo.android.momo\ncom.other.pkg\n' > "$T/w/compile.queue"
run_aot com.maimemo.android.momo >/dev/null || fail "T1: aot_fetch_pkg momo -1 failed"
cmp -s "$T/src/momo.odex" "$T/sys/data/app/com.maimemo.android.momo-1/oat/arm/base.odex" || fail "T1: odex mismatch"
cmp -s "$T/src/momo.art" "$T/sys/data/app/com.maimemo.android.momo-1/oat/arm/base.art" || fail "T1: art mismatch"
grep -qxF 'com.maimemo.android.momo' "$T/w/compile.queue" && fail "T1: momo not removed from compile.queue"

# T2: -2 exact match (langeasy / momo -2)
rm -rf "$T/sys/data/app/com.maimemo.android.momo-1"
mkdir -p "$T/sys/data/app/com.maimemo.android.momo-2"
cp "$T/src/momo.apk" "$T/sys/data/app/com.maimemo.android.momo-2/base.apk"
run_aot com.maimemo.android.momo >/dev/null || fail "T2: aot_fetch_pkg momo -2 failed"
cmp -s "$T/src/momo.odex" "$T/sys/data/app/com.maimemo.android.momo-2/oat/arm/base.odex" || fail "T2: -2 odex mismatch"

# T3: Already compiled fast-skip (zero sha256sum calls)
: > "$T/sha_calls"
run_aot com.maimemo.android.momo >/dev/null || fail "T3: already-compiled fast-skip failed"
[ ! -s "$T/sha_calls" ] || fail "T3: sha256sum was called on already-compiled app"

# T4: Unlisted package zero-hash fast-path
mkdir -p "$T/sys/data/app/com.unlisted.app-1"
cp "$T/src/unlisted.apk" "$T/sys/data/app/com.unlisted.app-1/base.apk"
: > "$T/sha_calls"
if run_aot com.unlisted.app >/dev/null; then fail "T4: unlisted app should return 1"; fi
[ ! -s "$T/sha_calls" ] || fail "T4: zero-hash fast-path violated! sha256sum called: $(cat "$T/sha_calls")"

# T5: boot.art SHA mismatch -> returns 1, writes negative cache, leaves oat/arm untouched
mkdir -p "$T/sys/data/app/cn.com.langeasy.LangEasyLexis-1"
cp "$T/src/langeasy.apk" "$T/sys/data/app/cn.com.langeasy.LangEasyLexis-1/base.apk"
printf 'TAMPERED_BOOT_ART' > "$T/r/system/framework/arm/boot.art"
if run_aot cn.com.langeasy.LangEasyLexis >/dev/null; then fail "T5: should fail on boot.art mismatch"; fi
[ ! -e "$T/sys/data/app/cn.com.langeasy.LangEasyLexis-1/oat/arm/base.odex" ] || fail "T5: odex installed despite boot.art mismatch"
[ -s "$T/w/aot.miss.cn.com.langeasy.LangEasyLexis" ] || fail "T5: negative cache not written"

# Restore boot.art, test T6: base.apk SHA mismatch
printf 'BOOT_ART_IMAGE_V1' > "$T/r/system/framework/arm/boot.art"
rm -f "$T/w/aot.miss.cn.com.langeasy.LangEasyLexis"
printf 'MODIFIED_APK' > "$T/sys/data/app/cn.com.langeasy.LangEasyLexis-1/base.apk"
if run_aot cn.com.langeasy.LangEasyLexis >/dev/null; then fail "T6: should fail on base.apk mismatch"; fi
[ -s "$T/w/aot.miss.cn.com.langeasy.LangEasyLexis" ] || fail "T6: negative cache not written"

# Restore base.apk, test T7: corrupted tarball SHA mismatch
cp "$T/src/langeasy.apk" "$T/sys/data/app/cn.com.langeasy.LangEasyLexis-1/base.apk"
rm -f "$T/w/aot.miss.cn.com.langeasy.LangEasyLexis"
printf 'CORRUPT' > "$T/repo/langeasy-51110.tar.gz"
if run_aot cn.com.langeasy.LangEasyLexis >/dev/null; then fail "T7: should reject corrupted tarball"; fi
[ ! -e "$T/sys/data/.vd-aot.cn.com.langeasy.LangEasyLexis.tar.gz" ] || fail "T7: leftover corrupt tarball"

# T8: APP_AOT_CLOUD=0 kill switch
if APP_AOT_CLOUD=0 run_aot cn.com.langeasy.LangEasyLexis >/dev/null; then fail "T8: APP_AOT_CLOUD=0 should return 1"; fi

# T9: odex-only speed AOT (no base.art, like Fanqie 5.6.3.32) + stale base.art cleanup + fast-skip
printf 'FANQIE_APK_PAYLOAD_5.6.3.32' > "$T/src/fanqie.apk"
make_odex "$T/src/fanqie.odex" "FANQIE_SPEED_ODEX"
sh tools/cloud-aot.sh package --pkg com.dragon.read --apk "$T/src/fanqie.apk" \
    --boot-art "$T/r/system/framework/arm/boot.art" --odex "$T/src/fanqie.odex" \
    --out-dir "$T/repo" --base-url "$BASE_URL" --install-dir 1 --tag fanqie-5.6.3.32-speed >/dev/null
# Restore corrupted langeasy tarball before re-verifying full index
sh tools/cloud-aot.sh package --pkg cn.com.langeasy.LangEasyLexis --apk "$T/src/langeasy.apk" \
    --boot-art "$T/r/system/framework/arm/boot.art" --odex "$T/src/langeasy.odex" --art "$T/src/langeasy.art" \
    --out-dir "$T/repo" --base-url "$BASE_URL" --install-dir 1 --tag langeasy-51110 >/dev/null
sh tools/cloud-aot.sh verify --index "$T/repo/aot-index.json" --dir "$T/repo" >/dev/null

mkdir -p "$T/sys/data/app/com.dragon.read-1/oat/arm"
cp "$T/src/fanqie.apk" "$T/sys/data/app/com.dragon.read-1/base.apk"
printf 'STALE_APP_IMAGE' > "$T/sys/data/app/com.dragon.read-1/oat/arm/base.art"
rm -f "$T/w/aot-index.json"
run_aot com.dragon.read >/dev/null || fail "T9: odex-only aot_fetch_pkg fanqie failed"
cmp -s "$T/src/fanqie.odex" "$T/sys/data/app/com.dragon.read-1/oat/arm/base.odex" || fail "T9: fanqie odex mismatch"
[ ! -e "$T/sys/data/app/com.dragon.read-1/oat/arm/base.art" ] || fail "T9: stale base.art not removed"
: > "$T/sha_calls"
run_aot com.dragon.read >/dev/null || fail "T9: odex-only speed fast-skip failed"
[ ! -s "$T/sha_calls" ] || fail "T9: sha256sum called on already-compiled speed odex"

# T10: $W/aot-index.url discovery when AOT_INDEX_URL env var is unset
rm -rf "$T/sys/data/app/com.dragon.read-1/oat" "$T/w/aot-index.json"
printf '%s/aot-index.json\n' "$BASE_URL" > "$T/w/aot-index.url"
PATH="$T/bin:$PATH" R="$T/r" SYS="$T/sys" W="$T/w" APP_AOT_CLOUD=1 sh -c '
    t() { echo "LOG $*"; }
    . host/pw6/boot/lib/slim.sh
    aot_fetch_pkg com.dragon.read
' >/dev/null || fail "T10: aot-index.url file discovery failed"
cmp -s "$T/src/fanqie.odex" "$T/sys/data/app/com.dragon.read-1/oat/arm/base.odex" || fail "T10: fanqie odex mismatch"

# T11: simulate SSH locally, including replacing and restoring the reference profile.
export T
ref="$T/sys/data/misc/profiles/ref/com.dragon.read"
mkdir -p "$ref" "$T/sys/data/data/com.dragon.read"
printf old > "$ref/primary.prof"
printf 'pro\000001\000TEST' > "$T/primary.prof"
cat > "$T/bin/remote" <<'EOF'
#!/bin/sh
cmd=$(printf '%s\n' "$1" | sed "s|/mnt/base-us/veradroid/boot/ashell.sh|$T/bin/ashell|g;s|/mnt/base-us/system/veradroid/rootfs|$T/r|g;s|/mnt/base-us/system/veradroid|$T/sys|g")
sh -c "$cmd"
EOF
chmod +x "$T/bin/remote"
cat > "$T/bin/ashell" <<'EOF'
case "$1" in
    "am force-stop "*) exit 0 ;;
    *"compile --check-prof false -m speed-profile -f com.dragon.read")
        cmp primary.prof "$T/primary.prof" || exit 1
        [ -z "$FAIL_COMPILE" ] || exit 1
        printf 'oat\000compiler-filter\000speed-profile\000' > "$T/sys/data/app/com.dragon.read-1/oat/arm/base.odex" ;;
    *) exit 1 ;;
esac
EOF
harvest() {
    sh tools/cloud-aot.sh harvest --pkg com.dragon.read --ssh-cmd "$T/bin/remote" \
        --base-url "$BASE_URL" --out-dir "$T/repo" --tag fanqie-5.6.3.32-pgo --filter speed-profile "$@"
}
if harvest --no-compile >/dev/null 2>&1; then fail "accepted speed as PGO"; fi
if harvest --profile "$T/src/fanqie.apk" >/dev/null 2>&1; then fail "accepted non-profile"; fi
if FAIL_COMPILE=1 harvest --profile "$T/primary.prof" >/dev/null 2>&1; then fail "compile failure ignored"; fi
[ "$(cat "$ref/primary.prof")" = old ] || fail "lost profile on failure"
harvest --profile "$T/primary.prof" >/dev/null
[ "$(cat "$ref/primary.prof")" = old ] || fail "lost profile on success"
harvest --no-compile >/dev/null
sh tools/cloud-aot.sh verify --index "$T/repo/aot-index.json" --dir "$T/repo"
grep -q '"compiler_filter": "speed-profile"' "$T/repo/aot-index.json" || fail "missing PGO metadata"

python3 - "$T/repo/aot-index.json" <<'PYTAG' || fail "stale or duplicate Fanqie tag"
import json, sys
with open(sys.argv[1]) as f:
    entries = [a for a in json.load(f)["apps"] if a["pkg"] == "com.dragon.read"]
assert [a["tag"] for a in entries] == ["fanqie-5.6.3.32-pgo"]
PYTAG

# T12: explicitly migrate full speed to PGO and retain odex-only PGO on boot.
oat="$T/sys/data/app/com.dragon.read-1/oat/arm"
cp "$T/src/fanqie.odex" "$oat/base.odex"
rm -f "$T/w/aot-index.json"
APP_COMPILE=speed-profile run_aot com.dragon.read >/dev/null
grep -aq speed-profile "$oat/base.odex" || fail "PGO migration"
: > "$T/sha_calls"
run_aot com.dragon.read >/dev/null
[ ! -s "$T/sha_calls" ] || fail "PGO without app image fetched twice"

# T13: no full-speed recompile; never read a huge sparse odex.
for h in pw6 k49 legacy; do (
    W="$T/w/$h"; SYS="$T/sys"; LOG="$T/log"; X="$T"
    mkdir -p "$W"
    . "host/$h/boot/lib/compile.sh"
    app_dir() { echo "$1-1"; }
    [ "$(APP_COMPILE=speed-profile compile_mode)" = speed-profile ] || fail "$h filter"
    [ "$(compile_pkg_mode com.dragon.read speed)" = speed-profile ] || fail "$h PGO retention"
    odex_filter() { echo interpret-only; }
    compile_low_big() { return 1; }
    compile_timed_out() { return 1; }
    compile_has_profile() { return 1; }
    [ "$(compile_pkg_mode com.dragon.read speed)" = interpret-only ] || fail "$h missing profile"
    compile_has_profile() { return 0; }
    [ "$(compile_pkg_mode com.dragon.read speed)" = speed-profile ] || fail "$h local PGO"
    [ "$h" != legacy ] || exit 0
    SYS="$T/prefault"
    for mb in 70 218; do
        dir="$SYS/data/app/test-$mb/oat/arm"
        mkdir -p "$dir"; truncate -s "${mb}M" "$dir/base.odex"
    done
    lowmem_ram() { return 1; }
    alive() { return 1; }
    mem_avail_mb() { echo 500; }
    pgrep() { return 1; }
    ionice() { echo "$*" >> "$W/reads"; }
    t() { :; }
    compile_prefault
    wait
    grep -q test-70 "$W/reads" || fail "$h skipped normal prefault"
    if grep -q test-218 "$W/reads"; then fail "$h oversized prefault"; fi
); done
# T14: an odex-only -2 build can be the sole published artifact.
sh tools/cloud-aot.sh package --pkg com.example.pgo --apk "$T/src/fanqie.apk" \
    --boot-art "$T/r/system/framework/arm/boot.art" --odex "$oat/base.odex" --filter speed-profile \
    --out-dir "$T/repo" --base-url "$BASE_URL" --install-dir 2 >/dev/null
mkdir -p "$T/sys/data/app/com.example.pgo-2"
cp "$T/src/fanqie.apk" "$T/sys/data/app/com.example.pgo-2/base.apk"
rm -f "$T/w/aot-index.json"
run_aot com.example.pgo >/dev/null || fail "standalone -2 PGO"
cmp "$oat/base.odex" "$T/sys/data/app/com.example.pgo-2/oat/arm/base.odex"
echo "cloud-aot-test: ok (14/14)"
