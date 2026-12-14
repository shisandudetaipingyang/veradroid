// SPDX-License-Identifier: GPL-3.0-or-later
pub const PACKAGE: &str = "com.dragon.read";
pub const TARGET_VERSION_CODE: u32 = 56332;
pub const TARGET_VERSION_NAME: &str = "5.6.3.32";
pub const DISPLAY_PROFILE: &str = "KFB_SMOOTH=2;KFB_FLASH=12;OEC_FLING=1;OEC_SMOOTH=1;OEC_TOAST=1;OEC_DLGBORDER=1;OEC_PAGEKEY=1";
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ComponentSpec { pub name: &'static str, pub process: &'static str, pub kind: &'static str, pub reason: &'static str }
macro_rules! cs { ($($n:literal, $p:literal, $k:literal, $r:literal;)*) => { &[$(ComponentSpec { name: $n, process: $p, kind: $k, reason: $r }),*] }; }
    pub const SLIM_COMPONENTS: &[ComponentSpec] = cs! {
    "com.dragon.read.ad.openingscreenad.OpeningScreenADActivity", "<main>", "activity", "Warm-resume ad splash";
    "com.ss.android.message.NotifyService", ":push", "service", "ByteDance push daemon";
    "com.ss.android.message.log.LogService", ":push", "service", "Push log upload"; "com.bytedance.push.alliance.partner.Provider4", ":push", "provider", "Push alliance wake"; "com.ss.android.newmedia.redbadge.RedBadgePushProcessService", ":push", "service", "Launcher red-badge service"; "com.bytedance.common.process.service.CrossProcessServiceForPush", ":push", "service", "Cross-process push IPC";
    "com.bytedance.common.wschannel.server.WsChannelService", ":push", "service", "Push WebSocket keepalive"; "com.taobao.agoo.AgooCommondReceiver", ":pushservice", "receiver", "Umeng/Agoo push receiver"; "com.bytedance.common.process.service.CrossProcessServiceForPushService", ":pushservice", "service", "Cross-process pushservice IPC"; "com.xiaomi.push.service.XMPushService", ":pushservice", "service", "Xiaomi push service";
    "com.xiaomi.push.service.XMJobService", ":pushservice", "service", "Xiaomi push job"; "com.xiaomi.push.service.receivers.PingReceiver", ":pushservice", "receiver", "Xiaomi push heartbeat"; "com.taobao.accs.ChannelService", ":pushservice", "service", "ACCS channel daemon"; "com.taobao.accs.EventReceiver", ":pushservice", "receiver", "ACCS event receiver";
    "com.taobao.accs.ServiceReceiver", ":pushservice", "receiver", "ACCS service receiver"; "com.taobao.accs.internal.AccsJobService", ":pushservice", "service", "ACCS job service"; "com.taobao.accs.ChannelService$KernelService", ":pushservice", "service", "ACCS kernel keepalive"; "com.umeng.message.UmengIntentService", ":pushservice", "service", "Umeng intent service";
    "com.umeng.message.XiaomiIntentService", ":pushservice", "service", "Umeng Xiaomi bridge"; "com.umeng.message.UmengMessageIntentReceiverService", ":pushservice", "service", "Umeng receiver service"; "com.huawei.hms.support.api.push.service.HmsMsgService", ":pushservice", "service", "Huawei HMS push service"; "com.bytedance.push.alliance.partner.Provider1", ":smp", "provider", "Push alliance provider";
    "com.bytedance.push.alliance.partner.Provider2", ":smp", "provider", "Push alliance provider"; "com.bytedance.push.alliance.partner.Provider3", ":smp", "provider", "Push alliance provider"; "com.bytedance.push.alliance.partner.Service1", ":smp", "service", "Push alliance service"; "com.bytedance.push.alliance.partner.Service2", ":smp", "service", "Push alliance service";
    "com.bytedance.push.alliance.partner.Service3", ":smp", "service", "Push alliance service"; "com.a.a.XmFgService21", ":smp", "service", "Alliance fg keepalive"; "com.a.a.XmFgService22", ":smp", "service", "Alliance fg keepalive"; "com.a.a.XmFgService23", ":smp", "service", "Alliance fg keepalive";
    "com.a.b.SmpReceiver1", ":smp", "receiver", "Alliance wake receiver"; "com.a.b.SmpReceiver2", ":smp", "receiver", "Alliance wake receiver"; "com.a.b.SmpReceiver3", ":smp", "receiver", "Alliance wake receiver"; "com.heytap.msp.push.service.SmpDataMessageCallbackService", ":smp", "service", "OPPO/HeyTap SMP push";
    "com.heytap.msp.push.service.SmpCompatibleDataMessageCallbackService", ":smp", "service", "OPPO/HeyTap SMP push"; "com.bytedance.common.process.service.CrossProcessServiceForSmp", ":smp", "service", "Cross-process SMP IPC"; "com.xiaomi.mipush.sdk.SmpPushMessageHandler", ":smp", "service", "Xiaomi SMP handler"; "com.xiaomi.mipush.sdk.SmpMessageHandleService", ":smp", "service", "Xiaomi SMP service";
    "com.xiaomi.push.service.receivers.SmpMIPushMessageHandler", ":smp", "receiver", "Xiaomi SMP receiver"; "com.bytedance.push.settings.storage.SmpProcessSettingsProvider", ":smp", "provider", "SMP settings provider"; "com.vivo.push.sdk.service.CommandClientService", ":smp", "service", "vivo SMP push service"; "com.vivo.SmpVivoPushMessageReceiver", ":smp", "receiver", "vivo SMP push receiver";
    "com.bytedance.mira.am.KeepAlive", "<main>", "service", "Mira plugin keepalive"; "com.bytedance.mira.am.KeepAlive$InnerService", "<main>", "service", "Mira keepalive inner"; "com.dragon.read.appwidget.godbook.GodBookAppWidgetProvider", "<main>", "receiver", "Desktop widget (unused on Kindle)"; "com.dragon.read.appwidget.redpacket.RedPacketAppWidgetProvider", "<main>", "receiver", "Redpacket widget";
    "com.dragon.read.appwidget.hotbook.HotBookAppWidgetProvider", "<main>", "receiver", "Hotbook widget"; "com.dragon.read.appwidget.welfare.WelfareAppWidgetProvider", "<main>", "receiver", "Welfare widget"; "com.dragon.read.appwidget.bookshelf.BookshelfAppWidgetProvider", "<main>", "receiver", "Bookshelf widget"; "com.heytap.msp.push.service.DataMessageCallbackService", "<main>", "service", "OPPO/HeyTap push";
    "com.heytap.msp.push.service.CompatibleDataMessageCallbackService", "<main>", "service", "OPPO/HeyTap push"; "com.xiaomi.mipush.sdk.PushMessageHandler", "<main>", "service", "Xiaomi MiPush handler"; "com.xiaomi.mipush.sdk.MessageHandleService", "<main>", "service", "Xiaomi MiPush service"; "com.xiaomi.push.service.receivers.MIPushMessageHandler", "<main>", "receiver", "Xiaomi MiPush receiver";
    "com.umeng.message.NotificationProxyBroadcastReceiver", "<main>", "receiver", "Umeng notification proxy"; "com.umeng.message.UmengMessageCallbackHandlerService", "<main>", "service", "Umeng callback handler"; "com.umeng.UmengMessageHandler", "<main>", "service", "Umeng message handler"; "com.umeng.message.UmengDownloadResourceService", "<main>", "service", "Umeng download service";
    "com.huawei.MessageService", "<main>", "service", "Huawei push service"; "com.huawei.hms.support.api.push.PushMsgReceiver", "<main>", "receiver", "Huawei push receiver"; "com.huawei.hms.support.api.push.PushReceiver", "<main>", "receiver", "Huawei push receiver"; "com.vivo.push.sdk.service.MainCommandClientService", "<main>", "service", "vivo push service";
    "com.vivo.VivoPushMessageReceiver", "<main>", "receiver", "vivo push receiver";
    "com.dragon.read.push.PushMessageHandler", "<main>", "service", "Vendor push dispatch";
    "com.bytedance.applog.collector.Collector", "<main>", "receiver", "AppLog telemetry";
    "com.ss.android.newmedia.redbadge.RedbadgeHandler", "<main>", "service", "Push badge updates";
    "com.taobao.accs.data.MsgDistributeService", "<main>", "service", "ACCS push dispatch";
    "org.android.agoo.accs.AgooService", "<main>", "service", "Agoo push bridge";
};
pub fn is_ui_critical_thread(pid: i32, tid: i32, comm: &str) -> bool {
    tid == pid || comm == "RenderThread" || comm == "UIThread" || comm.starts_with("hwuiTask")
}
pub fn is_noise_thread(comm: &str) -> bool {
    if vdfanqie_shim::is_ad_worker(comm) { return true; }
    const PATS: &[&[u8]] = &[
        b"apm", b"npth", b"upload", b"report", b"metrics", b"tracker", b"umeng", b"accs", b"agoo", b"mipush",
        b"hms", b"luckydog", b"pangle", b"csj", b"tinker", b"gecko", b"push_", b"log_", b"logreaper",
        b"looper_monitor", b"monitorexec", b"turing",
    ];
    let h = comm.as_bytes();
    PATS.iter().any(|p| h.len() >= p.len() && h.windows(p.len()).any(|w| w.eq_ignore_ascii_case(p)))
}
pub fn is_pushservice_process(cmdline: &str) -> bool { cmdline == "com.dragon.read:pushservice" }
pub fn is_parasite_subprocess(cmdline: &str) -> bool {
    const P: &[&str] = &["push", "pushservice", "smp", "miniapp", "minigame", "uploadLogProcess", "apm_memory_upload", "widgetProvider", "mist", "depths"];
    cmdline.strip_prefix("com.dragon.read:").is_some_and(|s| P.iter().any(|p| s.starts_with(p)))
}
pub fn emit_appslim_block() -> String {
    use std::fmt::Write;
    let mut out = String::from(concat!(
        "# ---- 番茄免费小说 5.6.3.32（56332）----\n",
        "# 9 DEX / 68.2 MB：停用 :push / :pushservice / :smp 与主进程小部件、厂商推送、Mira 保活及开屏广告（共 68 项），\n",
        "# 保留主进程 ContentProvider、:downloader、:sandboxed_process* 与 :privileged_process*，确保书城、阅读与登录正常。\n",
        "com.dragon.read 56332 @default=on\n"
    ));
    for s in SLIM_COMPONENTS { let _ = writeln!(out, "com.dragon.read 56332 {}    # {} ({})", s.name, s.process, s.reason); }
    out
}
