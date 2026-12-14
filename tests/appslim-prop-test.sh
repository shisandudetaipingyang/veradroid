#!/bin/sh
# Property-based & invariant test suite for appslim.sh, appslim.conf, and appprofiles.conf.
set -e
cd "$(dirname "$0")/.." || exit 2
fail() { echo "FAIL: $*"; exit 1; }

# P1: appslim.conf invariants (lo <= hi, no leading-dot, valid classes, momo=5, langeasy=7, @default=on)
C=host/pw6/boot/appslim.conf
bad_p1=$(awk '
    /^[ \t]*(#|$)/ { next }
    { sub(/[ \t]*#.*/, "") }
    {
        if (NF < 3 || NF > 4) { print "bad_nf:" $0; next }
        if (NF == 4 && $4 != "@lowmem") { print "bad_flag:" $0; next }
        if ($2 ~ /^[0-9]+-[0-9]+$/) {
            split($2, r, "-"); if (r[1]+0 > r[2]+0) print "inverted_range:" $0
        }
        if ($3 !~ /^@default=/ && $3 ~ /^\./) print "leading_dot:" $0
        if ($3 ~ /Activity$|\.account\.|Login|Authenticator/ && !($1 == "com.dragon.read" && $2 == "56332" && $3 == "com.dragon.read.ad.openingscreenad.OpeningScreenADActivity")) print "forbidden:" $0
    }
' "$C")
[ -z "$bad_p1" ] || fail "P1: $bad_p1"

for pkg_cnt in "com.maimemo.android.momo:5" "cn.com.langeasy.LangEasyLexis:11"; do
    pkg=${pkg_cnt%:*}; want_n=${pkg_cnt#*:}
    for mem in 480000 1000000; do
        got=$(VD=host/pw6 SYS=/nonexistent W=/tmp X=/tmp MEMKB=$mem sh -c '
            lowmem_ram() { [ $MEMKB -lt 700000 ]; }
            . host/pw6/boot/lib/appslim.sh
            def=$(appslim_default "'"$pkg"'" 999)
            cnt=$(appslim_rows "'"$pkg"'" 999 | grep -c "^[A-Za-z]")
            echo "$def:$cnt"
        ')
        [ "$got" = "on:$want_n" ] || fail "P1 ($pkg mem=$mem): got $got, want on:$want_n"
    done
done

grep -q "cn.com.langeasy.LangEasyLexis \* com.taobao.accs.data.MsgDistributeService" "$C" || fail "P1: langeasy missing ACCS MsgDistributeService"
grep -q "cn.com.langeasy.LangEasyLexis \* com.taobao.accs.ChannelService" "$C" || fail "P1: langeasy missing ACCS ChannelService"

# P2: appprofiles.conf parity & both apps present with valid keys
for h in k49 legacy; do
    cmp -s host/pw6/boot/appprofiles.conf host/$h/boot/appprofiles.conf || fail "P2: appprofiles.conf differs on $h"
done
grep -q '^com\.maimemo\.android\.momo KFB_MODE=1;KFB_FLASH=6' host/pw6/boot/appprofiles.conf || fail "P2: momo missing in appprofiles.conf"
grep -q '^cn\.com\.langeasy\.LangEasyLexis KFB_SMOOTH=2;KFB_FLASH=6;OEC_TOAST=1' host/pw6/boot/appprofiles.conf || fail "P2: langeasy missing in appprofiles.conf"

# Setup sandbox for P3-P10
T=$(mktemp -d) || exit 2
trap 'rm -rf "$T"' EXIT
mkdir -p "$T/vd/boot" "$T/sys/data/system" "$T/w/kfb" "$T/bin" "$T/pm"

cat > "$T/bin/service" <<'SVC'
#!/bin/sh
D=$(dirname "$0")/../pm; code=$3; p=$7; c=$9; st=${11}
[ -f "$D/fail_all" ] && { echo "Error: broken binder"; exit 1; }
[ -f "$D/fail_cls" ] && grep -qxF "$c" "$D/fail_cls" && { echo "Error: broken binder"; exit 1; }
[ -f "$D/vc.$p" ] || { echo "Result: Parcel(fffffffd 00000000 '....')"; exit 0; }
case "$code" in
    87) v=$(awk -v c="$c" '$1 == c { print $2 }' "$D/state.$p" 2>/dev/null); printf 'Result: Parcel(00000000 %08x   %s)\n' "${v:-0}" "'........'" ;;
    86) grep -qxF "$c" "$D/classes.$p" || { echo "Result: Parcel(fffffffd 0000002c 006f0043 '....')"; exit 0; }
        { awk -v c="$c" '$1 != c' "$D/state.$p" 2>/dev/null; echo "$c $st"; } > "$D/state.$p.tmp"; mv "$D/state.$p.tmp" "$D/state.$p"
        echo "$p $c $st" >> "$D/calls"; echo "Result: Parcel(00000000    '....')" ;;
esac
SVC
cat > "$T/ns" <<'NS'
#!/bin/sh
shift; shift; s=$1; shift
exec sh -c "$(printf '%s' "$s" | sed "s#export PATH=/system/bin:/system/xbin;#export PATH=$(dirname "$0")/bin:\$PATH;#")" "$@"
NS
chmod +x "$T/bin/service" "$T/ns"

run() {
    VD=$T/vd SYS=$T/sys W=$T/w X=$T/w/kfb TT=$T MEMKB=${MEMKB:-480000} APP_SLIM=${APP_SLIM:-auto} sh -c '
    t() { :; }; vd_in() { echo "$TT/ns"; }; vd_timeout() { shift; "$@"; }
    adb_sh() { case "$*" in *boot_completed*) echo 1 ;; "dumpsys package "*) p=${*##* }; [ -f $TT/pm/vc.$p ] && echo "    versionCode=$(cat $TT/pm/vc.$p)" ;; esac; }
    lowmem_ram() { [ $MEMKB -lt 700000 ]; }
    . host/pw6/boot/lib/appslim.sh
    '"$1"
}

# P3 (I1a): '$' and '.' regex metacharacters in class names
cat > "$T/vd/boot/appslim.conf" <<'CONF'
com.ex.meta 100-200 @default=on
com.ex.meta 100-200 com.ex.meta.Foo
com.ex.meta 100-200 com.ex.meta.Foo$Bar
com.ex.meta 100-200 com.ex.meta.A.B
com.ex.meta 100-200 com.ex.meta.AXB
com.ex.inv 200-100 @default=on
com.ex.inv 200-100 com.ex.inv.Svc
CONF
printf '%s\n' com.ex.meta.Foo 'com.ex.meta.Foo$Bar' com.ex.meta.A.B com.ex.meta.AXB > "$T/pm/classes.com.ex.meta"
echo 'com.ex.meta.Foo$Bar 1' > "$T/pm/state.com.ex.meta"
echo 150 > "$T/pm/vc.com.ex.meta"
echo '<packages><package name="com.ex.meta" version="150" /><package name="comXaXb" version="999" /></packages>' > "$T/sys/data/system/packages.xml"

run 'appslim_apply com.ex.meta boot'
[ "$(wc -l < "$T/sys/appslim/com.ex.meta.list" | tr -d ' ')" = 4 ] || fail "P3: expected 4 lines in .list"
run 'appslim_apply com.ex.meta boot'
[ "$(wc -l < "$T/sys/appslim/com.ex.meta.list" | tr -d ' ')" = 4 ] || fail "P3: duplicate after 2nd apply"
APP_SLIM=0 run 'appslim_apply com.ex.meta restore'
[ ! -f "$T/sys/appslim/com.ex.meta.list" ] || fail "P3: .list left after restore"
[ "$(awk '$1=="com.ex.meta.Foo$Bar"{print $2}' "$T/pm/state.com.ex.meta")" = 1 ] || fail "P3: Foo\$Bar state not restored to 1"

# P4 (I1b): literal package name matching in appslim_vc
v_miss=$(run 'appslim_vc com.a.b')
[ -z "$v_miss" ] || fail "P4: com.a.b matched comXaXb ($v_miss)"

# P5 (I2): empty/non-numeric vc, inverted range 200-100, and boundary checks
[ -z "$(run 'appslim_rows com.ex.meta ""')" ] || fail "P5: empty vc matched rows"
[ -z "$(run 'appslim_rows com.ex.meta abc')" ] || fail "P5: non-numeric vc matched rows"
[ -z "$(run 'appslim_rows com.ex.inv 150')" ] || fail "P5: inverted range 200-100 matched 150"
[ -z "$(run 'appslim_rows com.ex.meta 99')" ] || fail "P5: lo-1 matched"
[ -n "$(run 'appslim_rows com.ex.meta 100')" ] || fail "P5: lo did not match"
[ -n "$(run 'appslim_rows com.ex.meta 200')" ] || fail "P5: hi did not match"
[ -z "$(run 'appslim_rows com.ex.meta 201')" ] || fail "P5: hi+1 matched"

# P6 (I3): 25 randomized state-vector property trials
rm -f "$T/sys/appslim/"* "$T/pm/calls"
printf '%s\n' com.ex.meta.Foo 'com.ex.meta.Foo$Bar' com.ex.meta.A.B > "$T/pm/classes.com.ex.meta"
# Note: com.ex.meta.AXB intentionally omitted from classes to represent "gone" in some trials
trial=1
seed=42
while [ "$trial" -le 25 ]; do
    : > "$T/pm/state.com.ex.meta"
    for cls in com.ex.meta.Foo 'com.ex.meta.Foo$Bar' com.ex.meta.A.B; do
        seed=$(( (seed * 1103515245 + 12345) & 2147483647 ))
        st=$(( seed % 3 ))
        echo "$cls $st" >> "$T/pm/state.com.ex.meta"
    done
    cp "$T/pm/state.com.ex.meta" "$T/pm/init_state"
    rm -f "$T/sys/appslim/com.ex.meta.list" "$T/pm/calls"
    run 'appslim_apply com.ex.meta boot'
    # Verify all present targets are 2
    for cls in com.ex.meta.Foo 'com.ex.meta.Foo$Bar' com.ex.meta.A.B; do
        got=$(awk -v c="$cls" '$1==c{print $2}' "$T/pm/state.com.ex.meta")
        [ "$got" = 2 ] || fail "P6 trial $trial: $cls is $got, expected 2"
    done
    # Verify idempotency: 2nd run makes 0 set calls
    c0=$([ -f "$T/pm/calls" ] && wc -l < "$T/pm/calls" | tr -d ' ' || echo 0)
    run 'appslim_apply com.ex.meta boot'
    c1=$([ -f "$T/pm/calls" ] && wc -l < "$T/pm/calls" | tr -d ' ' || echo 0)
    [ "$c0" = "$c1" ] || fail "P6 trial $trial: not idempotent ($c0 -> $c1)"
    # Verify round-trip restore
    APP_SLIM=0 run 'appslim_apply com.ex.meta restore'
    [ ! -f "$T/sys/appslim/com.ex.meta.list" ] || fail "P6 trial $trial: .list not removed"
    for cls in com.ex.meta.Foo 'com.ex.meta.Foo$Bar' com.ex.meta.A.B; do
        want_s=$(awk -v c="$cls" '$1==c{print $2}' "$T/pm/init_state")
        got_s=$(awk -v c="$cls" '$1==c{print $2}' "$T/pm/state.com.ex.meta")
        [ "$got_s" = "$want_s" ] || fail "P6 trial $trial: $cls restored to $got_s, want $want_s"
    done
    trial=$((trial + 1))
done

# P7 (I3b): Partial restore failure retains failed component in .list and retries cleanly
printf '%s\n' com.ex.meta.Foo 'com.ex.meta.Foo$Bar' com.ex.meta.A.B com.ex.meta.AXB > "$T/pm/classes.com.ex.meta"
printf '%s\n' 'com.ex.meta.Foo 0' 'com.ex.meta.Foo$Bar 1' > "$T/pm/state.com.ex.meta"
run 'appslim_apply com.ex.meta boot'
echo 'com.ex.meta.Foo$Bar' > "$T/pm/fail_cls"
APP_SLIM=0 run 'appslim_apply com.ex.meta restore'
grep -qxF 'com.ex.meta.Foo$Bar 1' "$T/sys/appslim/com.ex.meta.list" || fail "P7: failed restore was dropped from .list"
rm -f "$T/pm/fail_cls"
APP_SLIM=0 run 'appslim_apply com.ex.meta restore'
[ ! -f "$T/sys/appslim/com.ex.meta.list" ] || fail "P7: .list not cleaned after retry"
[ "$(awk '$1=="com.ex.meta.Foo$Bar"{print $2}' "$T/pm/state.com.ex.meta")" = 1 ] || fail "P7: retry did not restore Foo\$Bar"

# P8: Foreground app protection
echo 'com.ex.meta' > "$T/w/appprof.pkg"
rm -f "$T/pm/calls"
run 'pidof() { echo 99999; }; mkdir -p /tmp/fgp99999; appslim_apply com.ex.meta boot' || true
# Better test: override cat or use a real process with oom_score_adj <= 100 (self $$)
mypid=$$
if [ -r "/proc/$mypid/oom_score_adj" ]; then
    echo 'com.ex.meta' > "$T/w/appprof.pkg"
    n_before=$([ -f "$T/pm/calls" ] && wc -l < "$T/pm/calls" | tr -d ' ' || echo 0)
    run 'pidof() { echo '"$mypid"'; }; appslim_apply com.ex.meta boot'
    n_after=$([ -f "$T/pm/calls" ] && wc -l < "$T/pm/calls" | tr -d ' ' || echo 0)
    [ "$n_before" = "$n_after" ] || fail "P8: foreground app was not skipped"
fi
rm -f "$T/w/appprof.pkg"

# P9 (I5): Lock ownership in appslim_unlock
mkdir -p "$T/w/appslim.lock"
echo 999999 > "$T/w/appslim.lock/pid"
run 'APPSLIM_PID=12345; appslim_unlock'
[ -d "$T/w/appslim.lock" ] || fail "P9: appslim_unlock removed another PID's lock"
rm -rf "$T/w/appslim.lock"

# P10: Performance gate (50 packages in packages.xml, production appslim.conf)
cp host/pw6/boot/appslim.conf "$T/vd/boot/appslim.conf"
{
    echo '<packages>'
    echo '<package name="com.maimemo.android.momo" version="913" />'
    echo '<package name="cn.com.langeasy.LangEasyLexis" version="377" />'
    i=1; while [ "$i" -le 48 ]; do echo "<package name=\"com.other.app$i\" version=\"$i\" />"; i=$((i+1)); done
    echo '</packages>'
} > "$T/sys/data/system/packages.xml"
ms=$(run '
    appslim_pm() { cat >/dev/null; }
    t0=$(python3 -c "import time; print(int(time.time()*1000))")
    appslim_sig >/dev/null; appslim_knobs; appslim_all boot
    t1=$(python3 -c "import time; print(int(time.time()*1000))")
    echo $((t1 - t0))
')
[ "$ms" -lt 250 ] || fail "P10: performance gate exceeded 250ms (got ${ms}ms)"

echo "appslim-prop-test: ok (${ms}ms)"
