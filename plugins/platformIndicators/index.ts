const { OptionType, definePlugin, definePluginSettings, stores, styles, ui } = equicord;

const STYLE_ID = "platform-indicators";
const STYLE_CSS = `.vc-platform-indicator {
    display: inline-flex;
    justify-content: center;
    align-items: center;
    gap: 2px;
}
.vc-platform-indicator-profile {
    margin: 0 1px;
    padding: 0 1px;
}
.vc-platform-indicator-message {
    position: relative;
    vertical-align: top;
    top: -1px;
}`;

const PLATFORM_LABELS: Record<string, string> = {
    desktop: "Desktop",
    web: "Web",
    mobile: "Mobile",
    embedded: "Embedded (Console or Game)",
    vr: "VR",
};

const PLATFORM_ICONS: Record<string, string> = {
    desktop: "icons/Laptop.svg",
    web: "icons/GlobeEarth.svg",
    mobile: "icons/MobilePhone.svg",
    embedded: "icons/GameController.svg",
    vr: "icons/VrHeadset.svg",
};

const STATUS_PRIORITY: Record<string, number> = {
    online: 3,
    idle: 2,
    dnd: 1,
    invisible: 0,
    offline: 0,
};

let removeMemberList: (() => void) | undefined;
let removeNicknameIcon: (() => void) | undefined;
let removeMessageDeco: (() => void) | undefined;
let removeStyle: (() => void) | undefined;
let running = false;

const platforms = new Map<string, Record<string, string>>(); // userId -> { desktop: "online", ... }

function syncSlots(): void {
    if (!running) return;
    const meta = {
        icon: "icons/UserPlatform.svg",
        tooltip: "Platform Indicators",
        color: "default" as const,
        showBots: settings.store.showBots,
        colorMobileIndicator: settings.store.colorMobileIndicator,
        consoleIcon: settings.store.ConsoleIcon,
        trackedUsers: platforms.size,
    };

    if (settings.store.list) {
        if (!removeMemberList) {
            removeMemberList = ui.memberList.add("platform-indicators", { ...meta, iconOnly: true });
        } else {
            ui.memberList.update("platform-indicators", { ...meta, iconOnly: true });
        }
    } else if (removeMemberList) {
        removeMemberList();
        removeMemberList = undefined;
    }

    if (settings.store.profiles) {
        if (!removeNicknameIcon) {
            removeNicknameIcon = ui.nicknameIcons.add("platform-indicators", { ...meta, iconOnly: true });
        } else {
            ui.nicknameIcons.update("platform-indicators", { ...meta, iconOnly: true });
        }
    } else if (removeNicknameIcon) {
        removeNicknameIcon();
        removeNicknameIcon = undefined;
    }

    if (settings.store.messages) {
        if (!removeMessageDeco) {
            removeMessageDeco = ui.messageDecorations.add("platform-indicators", { ...meta, iconOnly: true });
        } else {
            ui.messageDecorations.update("platform-indicators", { ...meta, iconOnly: true });
        }
    } else if (removeMessageDeco) {
        removeMessageDeco();
        removeMessageDeco = undefined;
    }
}

const settings = definePluginSettings({
    list: {
        type: OptionType.BOOLEAN,
        description: "Show indicators in the member list",
        default: true,
        onChange: () => syncSlots(),
    },
    profiles: {
        type: OptionType.BOOLEAN,
        description: "Show indicators in user profiles",
        default: true,
        onChange: () => syncSlots(),
    },
    messages: {
        type: OptionType.BOOLEAN,
        description: "Show indicators inside messages",
        default: true,
        onChange: () => syncSlots(),
    },
    colorMobileIndicator: {
        type: OptionType.BOOLEAN,
        description: "Whether to make the mobile indicator match the color of the user status.",
        default: true,
        restartNeeded: true,
        onChange: () => syncSlots(),
    },
    showBots: {
        type: OptionType.BOOLEAN,
        description: "Whether to show platform indicators on bots",
        default: false,
        restartNeeded: false,
        onChange: () => syncSlots(),
    },
    ConsoleIcon: {
        type: OptionType.SELECT,
        description: "What console icon to use",
        restartNeeded: true,
        onChange: () => syncSlots(),
        options: [
            { label: "Equicord", value: "equicord", default: true },
            { label: "Suncord", value: "suncord" },
            { label: "Vencord", value: "vencord" },
        ],
    },
});

function recordClientStatus(userId: unknown, cs: Record<string, unknown> | undefined): void {
    if (typeof userId !== "string" || !cs || typeof cs !== "object") return;
    const active: Record<string, string> = {};
    for (const [k, v] of Object.entries(cs)) {
        if (typeof v === "string" && v.length > 0 && v !== "offline") {
            active[k] = v;
        }
    }
    if (Object.keys(active).length > 0) platforms.set(userId, active);
    else platforms.delete(userId);
}

function recordOwnSessions(sessions: unknown, selfId?: string): void {
    const uid = selfId ?? stores.me()?.id;
    if (typeof uid !== "string" || !Array.isArray(sessions)) return;
    const sorted = [...sessions].sort((a: any, b: any) => {
        const pa = STATUS_PRIORITY[String(a?.status ?? "")] ?? 0;
        const pb = STATUS_PRIORITY[String(b?.status ?? "")] ?? 0;
        return pa - pb;
    });
    const ownStatus: Record<string, string> = {};
    for (const session of sorted) {
        const client = session?.client_info?.client;
        const status = session?.status;
        if (typeof client === "string" && client !== "unknown" && typeof status === "string" && status) {
            ownStatus[client] = status;
        }
    }
    recordClientStatus(uid, ownStatus);
}

function getClientStatus(userId: string): Record<string, string> | undefined {
    const cached = platforms.get(userId);
    if (cached && Object.keys(cached).length > 0) return cached;
    const storePresence = stores.presence(userId);
    if (storePresence?.client_status && typeof storePresence.client_status === "object") {
        recordClientStatus(userId, storePresence.client_status);
        return platforms.get(userId);
    }
    return undefined;
}

function platformBadges(keys: string[]): string {
    return keys
        .map(k => (k === "desktop" ? "🖥" : k === "mobile" ? "📱" : k === "web" ? "🌐" : k === "embedded" ? "🎮" : k === "vr" ? "🥽" : ""))
        .filter(Boolean)
        .join("");
}

function formatPlatformTooltip(cs: Record<string, string>): string {
    return Object.entries(cs)
        .map(([platform, status]) => {
            const label = PLATFORM_LABELS[platform] ?? (platform.charAt(0).toUpperCase() + platform.slice(1));
            return `${label} (${status})`;
        })
        .join(", ");
}

definePlugin({
    name: "PlatformIndicators",
    description: "Adds platform indicators (Desktop, Mobile, Web...) to users",
    authors: [
        { name: "kemo", id: "715746190813298788" },
        { name: "sunnie", id: "406028027768733696" },
        { name: "Nuckyz", id: "235834946571337729" },
        { name: "V", id: "343383572805058560" },
        { name: "neoarz", id: "218675193592283137" },
    ],
    tags: ["Appearance"],
    settings,

    start() {
        running = true;
        removeStyle = styles.register(STYLE_ID, STYLE_CSS);
        syncSlots();
    },

    stop() {
        running = false;
        removeStyle?.();
        removeStyle = undefined;
        removeMemberList?.();
        removeMemberList = undefined;
        removeNicknameIcon?.();
        removeNicknameIcon = undefined;
        removeMessageDeco?.();
        removeMessageDeco = undefined;
        platforms.clear();
    },

    gateway: {
        READY(data: {
            user?: { id?: string };
            sessions?: unknown[];
            presences?: any[];
            merged_presences?: { friends?: any[]; guilds?: any[][] };
            guilds?: { presences?: { user?: { id?: string }; user_id?: string; client_status?: Record<string, unknown> }[] }[];
        }) {
            if (Array.isArray(data?.sessions)) {
                recordOwnSessions(data.sessions, data.user?.id);
            }
            if (Array.isArray(data?.presences)) {
                for (const p of data.presences) recordClientStatus(p?.user?.id ?? p?.user_id, p?.client_status);
            }
            if (Array.isArray(data?.merged_presences?.friends)) {
                for (const p of data.merged_presences.friends) recordClientStatus(p?.user?.id ?? p?.user_id, p?.client_status);
            }
            if (Array.isArray(data?.merged_presences?.guilds)) {
                for (const gp of data.merged_presences.guilds) {
                    if (!Array.isArray(gp)) continue;
                    for (const p of gp) recordClientStatus(p?.user?.id ?? p?.user_id, p?.client_status);
                }
            }
            if (Array.isArray(data?.guilds)) {
                for (const g of data.guilds) {
                    if (!Array.isArray(g?.presences)) continue;
                    for (const p of g.presences) recordClientStatus(p?.user?.id ?? p?.user_id, p?.client_status);
                }
            }
            syncSlots();
        },
        GUILD_CREATE(g: { presences?: { user?: { id?: string }; client_status?: Record<string, unknown> }[] }) {
            if (!Array.isArray(g?.presences)) return;
            for (const p of g.presences) recordClientStatus(p?.user?.id, p?.client_status);
            syncSlots();
        },
        PRESENCE_UPDATE(p: { user?: { id?: string }; client_status?: Record<string, unknown> }) {
            recordClientStatus(p?.user?.id, p?.client_status);
        },
        PRESENCES_REPLACE(presences: { user?: { id?: string }; client_status?: Record<string, unknown> }[]) {
            if (!Array.isArray(presences)) return;
            for (const p of presences) recordClientStatus(p?.user?.id, p?.client_status);
        },
        SESSIONS_REPLACE(sessions: unknown[]) {
            recordOwnSessions(sessions);
            syncSlots();
        },
    },

    gatewayBefore: {
        MESSAGE_CREATE(msg: Record<string, any>) {
            if (!settings.store.messages || !msg?.author?.id) return;
            if (!settings.store.showBots && msg.author.bot) return;
            const cs = getClientStatus(msg.author.id);
            if (!cs) return;
            const keys = Object.keys(cs);
            if (keys.length === 0) return;
            const badges = platformBadges(keys);
            if (!badges) return;
            // Update message decoration tooltip with latest observed author platforms
            if (removeMessageDeco) {
                const primary = keys[0];
                ui.messageDecorations.update("platform-indicators", {
                    icon: PLATFORM_ICONS[primary] ?? "icons/UserPlatform.svg",
                    tooltip: `${msg.author.global_name || msg.author.username}: ${formatPlatformTooltip(cs)}`,
                    iconOnly: true,
                });
            }
            if (msg.member && typeof msg.member === "object") {
                const base = msg.member.nick || msg.author.global_name || msg.author.username || "";
                if (base && !base.includes(badges)) {
                    msg.member.nick = `${base} ${badges}`;
                    return msg;
                }
            }
        },
    },
});
