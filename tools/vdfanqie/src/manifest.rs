// SPDX-License-Identifier: GPL-3.0-or-later
//! Authoritative component, thread, and subprocess registry for
//! 番茄免费小说 5.6.3.32 (`com.dragon.read`, `versionCode 56332`).

pub const PACKAGE: &str = "com.dragon.read";
pub const TARGET_VERSION_CODE: u32 = 56332;
pub const TARGET_VERSION_NAME: &str = "5.6.3.32";
pub const DISPLAY_PROFILE: &str = "KFB_SMOOTH=2;KFB_FLASH=12;OEC_FLING=1;OEC_SMOOTH=1;OEC_TOAST=1;OEC_DLGBORDER=1;OEC_PAGEKEY=1";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ComponentSpec {
    pub name: &'static str,
    pub process: &'static str,
    pub kind: &'static str,
    pub reason: &'static str,
}

/// 62 verified non-essential background/bloat components from `com.dragon.read` 5.6.3.32.
/// Excludes main-process ContentProviders, `:downloader`, `:sandboxed_process*`, and
/// `:privileged_process*` so reading, bookshelf, bookstore, login, and WebView never break.
pub const SLIM_COMPONENTS: &[ComponentSpec] = &[
    // :push (7)
    ComponentSpec { name: "com.ss.android.message.NotifyService", process: ":push", kind: "service", reason: "ByteDance push daemon" },
    ComponentSpec { name: "com.ss.android.message.log.LogService", process: ":push", kind: "service", reason: "Push log upload" },
    ComponentSpec { name: "com.bytedance.push.alliance.partner.Provider4", process: ":push", kind: "provider", reason: "Push alliance wake" },
    ComponentSpec { name: "com.ss.android.newmedia.redbadge.RedBadgePushProcessService", process: ":push", kind: "service", reason: "Launcher red-badge service" },
    ComponentSpec { name: "com.bytedance.common.process.service.CrossProcessServiceForPush", process: ":push", kind: "service", reason: "Cross-process push IPC" },
    ComponentSpec { name: "com.bytedance.common.wschannel.server.WsChannelService", process: ":push", kind: "service", reason: "Push WebSocket keepalive" },

    // :pushservice (14)
    ComponentSpec { name: "com.taobao.agoo.AgooCommondReceiver", process: ":pushservice", kind: "receiver", reason: "Umeng/Agoo push receiver" },
    ComponentSpec { name: "com.bytedance.common.process.service.CrossProcessServiceForPushService", process: ":pushservice", kind: "service", reason: "Cross-process pushservice IPC" },
    ComponentSpec { name: "com.xiaomi.push.service.XMPushService", process: ":pushservice", kind: "service", reason: "Xiaomi push service" },
    ComponentSpec { name: "com.xiaomi.push.service.XMJobService", process: ":pushservice", kind: "service", reason: "Xiaomi push job" },
    ComponentSpec { name: "com.xiaomi.push.service.receivers.PingReceiver", process: ":pushservice", kind: "receiver", reason: "Xiaomi push heartbeat" },
    ComponentSpec { name: "com.taobao.accs.ChannelService", process: ":pushservice", kind: "service", reason: "ACCS channel daemon" },
    ComponentSpec { name: "com.taobao.accs.EventReceiver", process: ":pushservice", kind: "receiver", reason: "ACCS event receiver" },
    ComponentSpec { name: "com.taobao.accs.ServiceReceiver", process: ":pushservice", kind: "receiver", reason: "ACCS service receiver" },
    ComponentSpec { name: "com.taobao.accs.internal.AccsJobService", process: ":pushservice", kind: "service", reason: "ACCS job service" },
    ComponentSpec { name: "com.taobao.accs.ChannelService$KernelService", process: ":pushservice", kind: "service", reason: "ACCS kernel keepalive" },
    ComponentSpec { name: "com.umeng.message.UmengIntentService", process: ":pushservice", kind: "service", reason: "Umeng intent service" },
    ComponentSpec { name: "com.umeng.message.XiaomiIntentService", process: ":pushservice", kind: "service", reason: "Umeng Xiaomi bridge" },
    ComponentSpec { name: "com.umeng.message.UmengMessageIntentReceiverService", process: ":pushservice", kind: "service", reason: "Umeng receiver service" },
    ComponentSpec { name: "com.huawei.hms.support.api.push.service.HmsMsgService", process: ":pushservice", kind: "service", reason: "Huawei HMS push service" },

    // :smp (25)
    ComponentSpec { name: "com.bytedance.push.alliance.partner.Provider1", process: ":smp", kind: "provider", reason: "Push alliance provider" },
    ComponentSpec { name: "com.bytedance.push.alliance.partner.Provider2", process: ":smp", kind: "provider", reason: "Push alliance provider" },
    ComponentSpec { name: "com.bytedance.push.alliance.partner.Provider3", process: ":smp", kind: "provider", reason: "Push alliance provider" },
    ComponentSpec { name: "com.bytedance.push.alliance.partner.Service1", process: ":smp", kind: "service", reason: "Push alliance service" },
    ComponentSpec { name: "com.bytedance.push.alliance.partner.Service2", process: ":smp", kind: "service", reason: "Push alliance service" },
    ComponentSpec { name: "com.bytedance.push.alliance.partner.Service3", process: ":smp", kind: "service", reason: "Push alliance service" },
    ComponentSpec { name: "com.a.a.XmFgService21", process: ":smp", kind: "service", reason: "Alliance fg keepalive" },
    ComponentSpec { name: "com.a.a.XmFgService22", process: ":smp", kind: "service", reason: "Alliance fg keepalive" },
    ComponentSpec { name: "com.a.a.XmFgService23", process: ":smp", kind: "service", reason: "Alliance fg keepalive" },
    ComponentSpec { name: "com.a.b.SmpReceiver1", process: ":smp", kind: "receiver", reason: "Alliance wake receiver" },
    ComponentSpec { name: "com.a.b.SmpReceiver2", process: ":smp", kind: "receiver", reason: "Alliance wake receiver" },
    ComponentSpec { name: "com.a.b.SmpReceiver3", process: ":smp", kind: "receiver", reason: "Alliance wake receiver" },
    ComponentSpec { name: "com.heytap.msp.push.service.SmpDataMessageCallbackService", process: ":smp", kind: "service", reason: "OPPO/HeyTap SMP push" },
    ComponentSpec { name: "com.heytap.msp.push.service.SmpCompatibleDataMessageCallbackService", process: ":smp", kind: "service", reason: "OPPO/HeyTap SMP push" },
    ComponentSpec { name: "com.bytedance.common.process.service.CrossProcessServiceForSmp", process: ":smp", kind: "service", reason: "Cross-process SMP IPC" },
    ComponentSpec { name: "com.xiaomi.mipush.sdk.SmpPushMessageHandler", process: ":smp", kind: "service", reason: "Xiaomi SMP handler" },
    ComponentSpec { name: "com.xiaomi.mipush.sdk.SmpMessageHandleService", process: ":smp", kind: "service", reason: "Xiaomi SMP service" },
    ComponentSpec { name: "com.xiaomi.push.service.receivers.SmpMIPushMessageHandler", process: ":smp", kind: "receiver", reason: "Xiaomi SMP receiver" },
    ComponentSpec { name: "com.bytedance.push.settings.storage.SmpProcessSettingsProvider", process: ":smp", kind: "provider", reason: "SMP settings provider" },
    ComponentSpec { name: "com.vivo.push.sdk.service.CommandClientService", process: ":smp", kind: "service", reason: "vivo SMP push service" },
    ComponentSpec { name: "com.vivo.SmpVivoPushMessageReceiver", process: ":smp", kind: "receiver", reason: "vivo SMP push receiver" },

    // <main> keepalive / widgets / vendor push (19)
    ComponentSpec { name: "com.bytedance.mira.am.KeepAlive", process: "<main>", kind: "service", reason: "Mira plugin keepalive" },
    ComponentSpec { name: "com.bytedance.mira.am.KeepAlive$InnerService", process: "<main>", kind: "service", reason: "Mira keepalive inner" },
    ComponentSpec { name: "com.dragon.read.appwidget.godbook.GodBookAppWidgetProvider", process: "<main>", kind: "receiver", reason: "Desktop widget (unused on Kindle)" },
    ComponentSpec { name: "com.dragon.read.appwidget.redpacket.RedPacketAppWidgetProvider", process: "<main>", kind: "receiver", reason: "Redpacket widget" },
    ComponentSpec { name: "com.dragon.read.appwidget.hotbook.HotBookAppWidgetProvider", process: "<main>", kind: "receiver", reason: "Hotbook widget" },
    ComponentSpec { name: "com.dragon.read.appwidget.welfare.WelfareAppWidgetProvider", process: "<main>", kind: "receiver", reason: "Welfare widget" },
    ComponentSpec { name: "com.dragon.read.appwidget.bookshelf.BookshelfAppWidgetProvider", process: "<main>", kind: "receiver", reason: "Bookshelf widget" },
    ComponentSpec { name: "com.heytap.msp.push.service.DataMessageCallbackService", process: "<main>", kind: "service", reason: "OPPO/HeyTap push" },
    ComponentSpec { name: "com.heytap.msp.push.service.CompatibleDataMessageCallbackService", process: "<main>", kind: "service", reason: "OPPO/HeyTap push" },
    ComponentSpec { name: "com.xiaomi.mipush.sdk.PushMessageHandler", process: "<main>", kind: "service", reason: "Xiaomi MiPush handler" },
    ComponentSpec { name: "com.xiaomi.mipush.sdk.MessageHandleService", process: "<main>", kind: "service", reason: "Xiaomi MiPush service" },
    ComponentSpec { name: "com.xiaomi.push.service.receivers.MIPushMessageHandler", process: "<main>", kind: "receiver", reason: "Xiaomi MiPush receiver" },
    ComponentSpec { name: "com.umeng.message.NotificationProxyBroadcastReceiver", process: "<main>", kind: "receiver", reason: "Umeng notification proxy" },
    ComponentSpec { name: "com.umeng.message.UmengMessageCallbackHandlerService", process: "<main>", kind: "service", reason: "Umeng callback handler" },
    ComponentSpec { name: "com.umeng.UmengMessageHandler", process: "<main>", kind: "service", reason: "Umeng message handler" },
    ComponentSpec { name: "com.umeng.message.UmengDownloadResourceService", process: "<main>", kind: "service", reason: "Umeng download service" },
    ComponentSpec { name: "com.huawei.MessageService", process: "<main>", kind: "service", reason: "Huawei push service" },
    ComponentSpec { name: "com.huawei.hms.support.api.push.PushMsgReceiver", process: "<main>", kind: "receiver", reason: "Huawei push receiver" },
    ComponentSpec { name: "com.huawei.hms.support.api.push.PushReceiver", process: "<main>", kind: "receiver", reason: "Huawei push receiver" },
    ComponentSpec { name: "com.vivo.push.sdk.service.MainCommandClientService", process: "<main>", kind: "service", reason: "vivo push service" },
    ComponentSpec { name: "com.vivo.VivoPushMessageReceiver", process: "<main>", kind: "receiver", reason: "vivo push receiver" },
];

pub fn is_ui_critical_thread(pid: i32, tid: i32, comm: &str) -> bool {
    if tid == pid {
        return true;
    }
    comm == "RenderThread"
        || comm == "UIThread"
        || comm.starts_with("hwuiTask")
}

pub fn is_noise_thread(comm: &str) -> bool {
    let lower = comm.to_ascii_lowercase();
    const NOISE_PATTERNS: &[&str] = &[
        "apm", "npth", "upload", "report", "metrics", "tracker",
        "umeng", "accs", "agoo", "mipush", "hms", "luckydog",
        "pangle", "csj", "tinker", "gecko", "push_", "log_",
    ];
    NOISE_PATTERNS.iter().any(|pat| lower.contains(pat))
}

pub fn is_parasite_subprocess(cmdline: &str) -> bool {
    let Some(suffix) = cmdline.strip_prefix("com.dragon.read:") else {
        return false;
    };
    const PARASITE_PREFIXES: &[&str] = &[
        "push",
        "pushservice",
        "smp",
        "miniapp",
        "minigame",
        "uploadLogProcess",
        "apm_memory_upload",
        "widgetProvider",
        "mist",
        "depths",
    ];
    PARASITE_PREFIXES.iter().any(|p| suffix.starts_with(p))
}

pub fn emit_appslim_block() -> String {
    let mut out = String::new();
    out.push_str("# ---- 番茄免费小说 5.6.3.32（56332）----\n");
    out.push_str("# 9 DEX / 68.2 MB：停用 :push / :pushservice / :smp 与主进程小部件、厂商推送、Mira 保活（共 62 项），\n");
    out.push_str("# 保留主进程 ContentProvider、:downloader、:sandboxed_process* 与 :privileged_process*，确保书城、阅读与登录正常。\n");
    out.push_str("com.dragon.read 56332 @default=on\n");
    for spec in SLIM_COMPONENTS {
        out.push_str(&format!(
            "com.dragon.read 56332 {}    # {} ({})\n",
            spec.name, spec.process, spec.reason
        ));
    }
    out
}
