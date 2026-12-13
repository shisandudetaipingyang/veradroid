# SPDX-License-Identifier: GPL-3.0-or-later
# 应用瘦身（per-app component slimming）。host/pw6、host/k49、host/legacy 三份一致（tests/appslim-test.sh 核对）。
APPSLIM_CONF="$VD/boot/appslim.conf"; APPSLIM_DIR="$SYS/appslim"; APPSLIM_GET=87; APPSLIM_SET=86
appslim_valid_pkg() { case "$1" in ''|*[!A-Za-z0-9._]*) return 1 ;; esac; [ ${#1} -le 200 ]; }
appslim_pkgs() { awk '/^[ \t]*(#|$)/{next}{print $1}' "$APPSLIM_CONF" 2>/dev/null | sort -u; }
appslim_vc() { awk -v p="$1" 'index($0,"name=\""p"\""){if(match($0,/version="[0-9]+"/)){print substr($0,RSTART+9,RLENGTH-10);exit}}' "$SYS/data/system/packages.xml" 2>/dev/null; }
appslim_vc_live() { adb_sh "dumpsys package $1" 2>/dev/null | tr -d '\r' | sed -n 's/^ *versionCode=\([0-9]*\).*/\1/p' | head -n 1; }
appslim_rows() {
    awk -v p="$1" -v vc="$2" -v lm="$(lowmem_ram 2>/dev/null && echo 1 || echo 0)" '
        BEGIN{if(vc!~/^[0-9]+$/)exit} /^[ \t]*(#|$)/{next} {sub(/[ \t]*#.*/,"")} $1!=p||NF<3{next} $4=="@lowmem"&&lm!=1{next}
        {r=$2;lo=0;hi=2147483647;if(r!="*"){if(r!~/^[0-9]*-?[0-9]*$/||r=="-")next;if(index(r,"-")){a=substr(r,1,index(r,"-")-1);b=substr(r,index(r,"-")+1);if(a!="")lo=a+0;if(b!="")hi=b+0}else{lo=r+0;hi=r+0}}
         if(lo<=hi&&vc+0>=lo&&vc+0<=hi)print $3}' "$APPSLIM_CONF" 2>/dev/null
}
appslim_default() {
    ad_d=$(appslim_rows "$1" "$2" | awk '/^@default=/{d=substr($0,10);h=1}/^[A-Za-z]/{c=1}END{if(!h&&c)d="off";print d}')
    case "$ad_d" in on) echo on ;; lowmem) lowmem_ram 2>/dev/null && echo on || echo off ;; '') ;; *) echo off ;; esac
}
appslim_user() {
    [ -s $X/appprof ] || { type appprof_publish >/dev/null 2>&1 && appprof_publish; }
    awk -v p="$1" '$1==p{n=split($3,a,";");for(i=1;i<=n;i++)if(a[i]~/^SLIM=[01]$/){print substr(a[i],6);exit}}' $X/appprof 2>/dev/null
}
appslim_want() {
    [ "${APPSLIM_FORCE_OFF:-0}" = 1 ] && { echo off; return 0; }
    case "${APP_SLIM:-auto}" in 0|off) echo off; return 0 ;; esac
    aw_d=$(appslim_default "$1" "$2"); [ -n "$aw_d" ] || { echo off; return 0; }
    case "$(appslim_user "$1")" in 1) echo on ;; 0) echo off ;; *) echo "$aw_d" ;; esac
}
appslim_pm() {
    ap_pref=$(vd_in) || return 1; [ -n "$ap_pref" ] || return 1
    vd_timeout 300 $ap_pref /system/bin/sh -c 'export PATH=/system/bin:/system/xbin; p=$1
        while read -r op c s; do
            case "$op" in g) r=$(service call package '$APPSLIM_GET' i32 1 s16 "$p" s16 "$c" i32 0 2>&1) ;;
                s) r=$(service call package '$APPSLIM_SET' i32 1 s16 "$p" s16 "$c" i32 "$s" i32 1 i32 0 2>&1) ;; *) continue ;; esac
            case "$r" in *"Result: Parcel("*) r=${r#*"Result: Parcel("}; r=${r%%")"*}
                set -- $r; echo "$c ${1:-err} ${2:-0}"; set -- "$p" ;; *) echo "$c err 0" ;; esac
        done' sh "$1"
}
appslim_lock() {
    [ "${APPSLIM_HELD:-0}" = 1 ] && return 0; al_n=0
    while ! mkdir $W/appslim.lock 2>/dev/null; do
        al_p=$(cat $W/appslim.lock/pid 2>/dev/null)
        [ -n "$al_p" ] && ! kill -0 "$al_p" 2>/dev/null && { rm -rf $W/appslim.lock; continue; }
        [ -n "$(find $W/appslim.lock -maxdepth 0 -mmin +10 2>/dev/null)" ] && { rm -rf $W/appslim.lock; continue; }
        [ $al_n -ge "${1:-120}" ] && return 1; sleep 2; al_n=$((al_n + 2))
    done; { read -r al_me _ < /proc/self/stat; } 2>/dev/null
    APPSLIM_PID=${al_me:-$$}; echo "$APPSLIM_PID" > $W/appslim.lock/pid; APPSLIM_HELD=1
}
appslim_unlock() { [ -n "${APPSLIM_PID:-}" ] && [ "$(cat $W/appslim.lock/pid 2>/dev/null)" = "$APPSLIM_PID" ] && rm -rf $W/appslim.lock; APPSLIM_HELD=0; }
appslim_apply() {
    if [ "${APPSLIM_HELD:-0}" != 1 ]; then appslim_lock 120 || { t "appslim: $1 skipped, another run is still busy"; return 0; }; appslim_apply "$@"; appslim_unlock; return 0; fi
    as_p=$1; as_why=${2:-}; appslim_valid_pkg "$as_p" || return 0
    case "$as_why" in appset|cmd|restore) ;; *)
        [ "$as_p" = "$(cat $W/appprof.pkg 2>/dev/null)" ] && for _as_pid in $(pidof "$as_p" 2>/dev/null); do
            _as_adj=$(cat "/proc/$_as_pid/oom_score_adj" 2>/dev/null)
            [ -n "$_as_adj" ] && [ "$_as_adj" -le 100 ] 2>/dev/null && {
                # The batch still records the installed version. Retry once Fanqie leaves the foreground.
                [ "$as_p" = com.dragon.read ] && : > "$W/appslim.fanqie.pending"
                t "appslim: $as_p skipped (running in foreground)"; return 0
            }
        done ;;
    esac; mkdir -p "$APPSLIM_DIR" 2>/dev/null; as_l="$APPSLIM_DIR/$as_p.list"
    vd_in >/dev/null 2>&1 && [ "$(adb_sh 'getprop sys.boot_completed' 2>/dev/null | tr -d '\r\n')" = 1 ] || return 0
    [ "$as_p" = com.dragon.read ] && rm -f "$W/appslim.fanqie.pending"
    if [ "$as_why" != install ] && [ -s "$SYS/data/system/packages.xml" ] && [ ! -f "$SYS/data/system/packages-backup.xml" ]; then as_vc=$(appslim_vc "$as_p"); else as_vc=$(appslim_vc_live "$as_p"); fi
    if [ -z "$as_vc" ]; then
        [ -s "$SYS/data/system/packages.xml" ] && [ ! -f "$SYS/data/system/packages-backup.xml" ] || return 0
        [ -f "$as_l" ] && { rm -f "$as_l"; t "appslim: $as_p not installed, record dropped"; }
        [ "${APPSLIM_BATCH:-0}" = 1 ] || appslim_knobs; return 0
    fi
    as_w=$(appslim_want "$as_p" "$as_vc"); as_want=; [ "$as_w" = on ] && as_want=$(appslim_rows "$as_p" "$as_vc" | awk '/^[A-Za-z]/ && !seen[$0]++')
    as_cur=; [ -n "$as_want" ] && as_cur=$(printf '%s\n' "$as_want" | sed 's/^/g /' | appslim_pm "$as_p")
    [ -f "$as_l" ] && as_lf="$as_l" || as_lf=/dev/null
    as_ops=$(awk -v want="$as_want" -v cur="$as_cur" -v pre_f="$as_l.pre" '
        BEGIN{n=split(want,w,"\n");for(i=1;i<=n;i++)if(w[i]!="")W[w[i]]=1}
        $1!=""&&!seen[$1]++{print $1,$2>pre_f;if($1 in W)K[$1]=$2;else print "s "$1" "($2=="1"?"1":"0")}
        END{n=split(cur,c,"\n");for(i=1;i<=n;i++){split(c[i],a," ");if(a[2]=="00000000"&&(a[3]+0)!=2){print "s "a[1]" 2";if(!(a[1] in K)&&!seen[a[1]]++)print a[1],((a[3]+0)==1?1:0)>pre_f}};close(pre_f)}
    ' "$as_lf" 2>/dev/null)
    as_out=; if [ -n "$as_ops" ]; then [ -s "$as_l.pre" ] && mv -f "$as_l.pre" "$as_l" || rm -f "$as_l.pre"; as_out=$(printf '%s\n' "$as_ops" | appslim_pm "$as_p"); else rm -f "$as_l.pre"; fi
    [ -f "$as_l" ] && as_lf="$as_l" || as_lf=/dev/null
    as_counts=$(awk -v want="$as_want" -v cur="$as_cur" -v out="$as_out" -v out_f="$as_l.tmp" '
        BEGIN{n=split(want,w,"\n");for(i=1;i<=n;i++)if(w[i]!="")W[w[i]]=1
            n=split(cur,c,"\n");for(i=1;i<=n;i++){split(c[i],a," ");if(a[2]=="00000000"&&(a[3]+0)!=2)NV[a[1]]=((a[3]+0)==1?1:0)}
            n=split(out,o,"\n");for(i=1;i<=n;i++){split(o[i],a," ");if(a[1]!="")ST[a[1]]=a[2]}}
        $1!=""&&!seen[$1]++{if($1 in W){if(!($1 in NV)||(ST[$1]=="00000000"||ST[$1]=="")){print $1,$2>out_f;if($1 in NV&&ST[$1]=="00000000")nd++;tot++}else if(($1 in NV)&&ST[$1]!="")miss++}
            else{st=($1 in ST)?ST[$1]:"err";if(st=="00000000")nr++;else if(st!="fffffffd"&&st!="ffffffff"){print $1,$2>out_f;tot++}}}
        END{close(out_f);printf "%d %d %d %d\n",tot+0,nd+0,nr+0,miss+0}
    ' "$as_lf" 2>/dev/null)
    [ -s "$as_l.tmp" ] && mv -f "$as_l.tmp" "$as_l" || rm -f "$as_l.tmp" "$as_l"
    set -- $as_counts; t "appslim: $as_p $as_vc ${as_why:+($as_why) }$as_w: ${1:-0} off (${2:-0} newly disabled, ${3:-0} restored$([ "${4:-0}" -gt 0 ] 2>/dev/null && echo ", $4 not in this version"))"
    appslim_bloat_plugins "$as_p" "$as_w"; [ "${APPSLIM_BATCH:-0}" = 1 ] || appslim_knobs
}
appslim_fix_dir() {
    [ -n "$1" ] && [ -d "$1" ] && [ -n "$2" ] && [ -d "$2" ] || return 0
    af_ug=$(stat -c '%u:%g' "$1" 2>/dev/null || ls -ldn "$1" 2>/dev/null | awk '$3~/^[0-9]+$/{print $3":"$4}'); [ -n "$af_ug" ] && [ "$af_ug" != "0:0" ] || return 0
    af_dug=$(stat -c '%u:%g' "$2" 2>/dev/null || ls -ldn "$2" 2>/dev/null | awk '$3~/^[0-9]+$/{print $3":"$4}')
    [ "$3" = new ] || [ "$af_dug" = "0:0" ] && { chown "$af_ug" "$2" 2>/dev/null && chmod 700 "$2" 2>/dev/null || true; }
}
appslim_bloat_plugins() {
    case "$1" in
        com.dragon.read) ab_root="$SYS/data/data/com.dragon.read/files"; ab_mk="plugins"
            [ -f "$ab_root/luckycat_gecko_root_dir" ] && [ ! -s "$ab_root/luckycat_gecko_root_dir" ] && rm -f "$ab_root/luckycat_gecko_root_dir" 2>/dev/null
            ab_list="plugins/com.dragon.read.plugin.awemeim plugins/com.dragon.read.plugin.appbrand plugins/com.dragon.read.plugin.clientai plugins/com.dragon.read.plugin.ecomsearch plugins/com.dragon.read.plugin.player plugins/com.dragon.read.plugin.offlinetts plugins/com.dragon.read.plugin.awemevideo plugins/com.dragon.read.plugin.im" ;;
        net.cpwxw.cpfiction) ab_root="$SYS/data/data/net.cpwxw.cpfiction"; ab_mk="files"
            ab_list="app_baidu_sdk_remote app_e_qq_com_dex app_e_qq_com_plugin app_qm app_sodler ksad_dynamic kwad_ex files/p_plugins files/lywm files/__xadsdk__remote__final__running__.dex" ;;
        *) return 0 ;;
    esac
    [ -d "$ab_root" ] || return 0
    if [ "$2" = on ]; then
        ab_new=; [ -d "$ab_root/$ab_mk" ] || { mkdir -p "$ab_root/$ab_mk" 2>/dev/null && ab_new=new; }; appslim_fix_dir "$ab_root" "$ab_root/$ab_mk" "$ab_new"; ab_n=0
        for ab_rel in $ab_list; do ab_t="$ab_root/$ab_rel"; [ -d "$ab_t" ] || [ ! -e "$ab_t" ] && { rm -rf "$ab_t" 2>/dev/null; touch "$ab_t" 2>/dev/null && chmod 000 "$ab_t" 2>/dev/null && ab_n=$((ab_n+1)); }; done
        [ "$1" = "net.cpwxw.cpfiction" ] && for ab_t in "$ab_root"/app_e_qq_com_*; do [ -d "$ab_t" ] && rm -rf "$ab_t" 2>/dev/null && ab_n=$((ab_n+1)); done
        [ "$ab_n" -gt 0 ] && t "appslim: $1 blocked $ab_n non-reading dynamic plugins"
    else for ab_rel in $ab_list; do ab_t="$ab_root/$ab_rel"; [ -f "$ab_t" ] && [ ! -s "$ab_t" ] && rm -f "$ab_t" 2>/dev/null; done
        appslim_fix_dir "$ab_root" "$ab_root/$ab_mk"; fi
}
appslim_all() {
    appslim_lock "${2:-120}" || { t "appslim: ($1) skipped, another run is still busy"; return 1; }; APPSLIM_BATCH=1
    if [ "$1" != install ] && [ -s "$SYS/data/system/packages.xml" ] && [ ! -f "$SYS/data/system/packages-backup.xml" ]; then
        aa_list=$( { awk 'NR==FNR{if(!/^[ \t]*(#|$)/)P[$1]=1;next}/<package /&&match($0,/name="[^"]+"/){p=substr($0,RSTART+6,RLENGTH-7);if(p in P)print p}' "$APPSLIM_CONF" "$SYS/data/system/packages.xml" 2>/dev/null; ls "$APPSLIM_DIR" 2>/dev/null | sed -n 's/\.list$//p'; } | grep . | sort -u )
    else aa_list=$( { appslim_pkgs; ls "$APPSLIM_DIR" 2>/dev/null | sed -n 's/\.list$//p'; } | sort -u ); fi
    for aa_p in $aa_list; do appslim_apply "$aa_p" "$1"; done
    APPSLIM_BATCH=0; appslim_knobs; appslim_sig > $W/appslim.sig 2>/dev/null; appslim_unlock
}
appslim_sig() { awk 'NR==FNR{if(!/^[ \t]*(#|$)/)P[$1]=1;next}/<package /&&match($0,/name="[^"]+"/){p=substr($0,RSTART+6,RLENGTH-7);if((p in P)&&match($0,/version="[0-9]+"/))V[p]=substr($0,RSTART+9,RLENGTH-10)}END{for(p in P)print p" "V[p]}' "$APPSLIM_CONF" "$SYS/data/system/packages.xml" 2>/dev/null | sort; }
appslim_tick() {
    [ -f $W/booted ] && [ ! -d $W/appslim.lock ] && [ -f $W/appslim.sig ] || return 0
    # Component overrides can change without a package version change. Only
    # recheck a channel we previously disabled, and let PM confirm live state.
    at_xml="$SYS/data/system/users/0/package-restrictions.xml"
    at_list="$APPSLIM_DIR/com.dragon.read.list"
    if [ -s "$at_list" ] && [ -f "$at_xml" ] && { [ ! -f "$W/appslim.fanqie.checked" ] || [ "$at_xml" -nt "$W/appslim.fanqie.checked" ]; }; then
        : > "$W/appslim.fanqie.checked"
        if grep -q '^com\.taobao\.accs\.ChannelService ' "$at_list" && awk '
            /<pkg / { fan = index($0, "name=\"com.dragon.read\""); enabled = 0 }
            /<enabled-components>/ { enabled = fan }
            /<\/enabled-components>|<\/pkg>/ { enabled = 0 }
            enabled && index($0, "name=\"com.taobao.accs.ChannelService\"") { found = 1; exit }
            END { exit !found }
        ' "$at_xml"; then
            : > "$W/appslim.fanqie.pending"
        fi
    fi
    if [ -f "$W/appslim.fanqie.pending" ] && [ "$(cat "$W/appprof.pkg" 2>/dev/null)" != com.dragon.read ]; then
        ( appslim_apply com.dragon.read retry ) &
        return 0
    fi
    at_m=$(stat -c %Y "$SYS/data/system/packages.xml" 2>/dev/null) || return 0; [ "$at_m" = "$(cat $W/appslim.mtime 2>/dev/null)" ] && return 0
    at_s=$(appslim_sig); [ "$at_s" = "$(cat $W/appslim.sig 2>/dev/null)" ] && { echo "$at_m" > $W/appslim.mtime; return 0; }
    ( appslim_all update 0 && echo "$at_m" > $W/appslim.mtime ) &
}
appslim_knobs() {
    [ -n "$X" ] && [ -d "$X" ] || return 0
    awk -v lm="$(lowmem_ram 2>/dev/null && echo 1 || echo 0)" -v adir="$APPSLIM_DIR" '
        ARGIND==1{if(/^[ \t]*(#|$)/)next;sub(/[ \t]*#.*/,"");if(NF<3)next;p=$1;r=$2;lo=0;hi=2147483647
            if(r!="*"){if(r!~/^[0-9]*-?[0-9]*$/||r=="-")next;if(index(r,"-")){a=substr(r,1,index(r,"-")-1);b=substr(r,index(r,"-")+1);if(a!="")lo=a+0;if(b!="")hi=b+0}else{lo=r+0;hi=r+0}}
            if(lo<=hi){n=++NR_P[p];RLO[p,n]=lo;RHI[p,n]=hi;RC[p,n]=$3;PKGS[p]=1}next}
        ARGIND==2{if(/<package /&&match($0,/name="[^"]+"/)){p=substr($0,RSTART+6,RLENGTH-7);if((p in PKGS)&&match($0,/version="[0-9]+"/))VC[p]=substr($0,RSTART+9,RLENGTH-10)}next}
        END{for(p in PKGS){vc=VC[p];if(vc!~/^[0-9]+$/)continue;def="";has_c=0
            for(i=1;i<=NR_P[p];i++)if(vc+0>=RLO[p,i]&&vc+0<=RHI[p,i]){c=RC[p,i];if(c~/^@default=/)def=substr(c,10);else if(c~/^[A-Za-z]/)has_c=1}
            if(def==""&&has_c)def="off";if(def=="on")d="on";else if(def=="lowmem")d=(lm==1?"on":"off");else if(def=="")continue;else d="off"
            cnt=0;lf=adir"/"p".list";while((getline line<lf)>0)if(line~/./)cnt++;close(lf)
            st=(cnt>0?"现在停用了 "cnt" 个":"现在没有停用");df=(d=="on"?"开":"关")
            print p" SLIM|后台瘦身：停掉推送、保活、日志上传等自己另开进程的后台部件，省内存、少占 CPU（不改应用本身；"st"；跟随 = 本机默认"df"）|开=1,关（恢复原样）=0"}}
    ' "$APPSLIM_CONF" "$SYS/data/system/packages.xml" 2>/dev/null | sort > $X/appknobs.pkg.tmp
    chmod 644 $X/appknobs.pkg.tmp 2>/dev/null && mv -f $X/appknobs.pkg.tmp $X/appknobs.pkg 2>/dev/null
}
appslim_cmd() {
    case "$1" in
        all) appslim_all cmd ;;
        restore) for ar_p in $(ls "$APPSLIM_DIR" 2>/dev/null | sed -n 's/\.list$//p'); do APPSLIM_FORCE_OFF=1; appslim_apply "$ar_p" restore; APPSLIM_FORCE_OFF=0; done
            for ar_p in com.dragon.read net.cpwxw.cpfiction; do appslim_bloat_plugins "$ar_p" off; done ;;
        *) appslim_valid_pkg "$1" && appslim_apply "$1" cmd ;;
    esac
}
