const { OptionType, definePlugin, definePluginSettings } = equicord;

const settings = definePluginSettings({
    list: {
        type: OptionType.BOOLEAN,
        description: "Show indicators in the member list",
        default: true,
    },
    profiles: {
        type: OptionType.BOOLEAN,
        description: "Show indicators in user profiles",
        default: true,
    },
    messages: {
        type: OptionType.BOOLEAN,
        description: "Show indicators inside messages",
        default: true,
    },
    colorMobileIndicator: {
        type: OptionType.BOOLEAN,
        description: "Whether to make the mobile indicator match the color of the user status.",
        default: true,
        restartNeeded: true,
    },
    showBots: {
        type: OptionType.BOOLEAN,
        description: "Whether to show platform indicators on bots",
        default: false,
    },
    ConsoleIcon: {
        type: OptionType.SELECT,
        description: "What console icon to use",
        restartNeeded: true,
        options: [
            { label: "Equicord", value: "equicord", default: true },
            { label: "Suncord", value: "suncord" },
            { label: "Vencord", value: "vencord" },
        ],
    },
});

const platforms = new Map<string, string[]>(); // userId -> ["desktop", "mobile", "web", "embedded"]

function recordClientStatus(userId: unknown, cs: Record<string, unknown> | undefined): void {
    if (typeof userId !== "string" || !cs || typeof cs !== "object") return;
    const active = Object.keys(cs).filter(k => Boolean(cs[k]));
    if (active.length > 0) platforms.set(userId, active);
    else platforms.delete(userId);
}

function platformBadges(keys: string[]): string {
    return keys
        .map(k => (k === "desktop" ? "🖥" : k === "mobile" ? "📱" : k === "web" ? "🌐" : k === "embedded" ? "🎮" : ""))
        .filter(Boolean)
        .join("");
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

    stop() {
        platforms.clear();
    },

    gateway: {
        READY(data: { guilds?: { presences?: { user?: { id?: string }; client_status?: Record<string, unknown> }[] }[] }) {
            if (!Array.isArray(data?.guilds)) return;
            for (const g of data.guilds) {
                if (!Array.isArray(g?.presences)) continue;
                for (const p of g.presences) recordClientStatus(p?.user?.id, p?.client_status);
            }
        },
        GUILD_CREATE(g: { presences?: { user?: { id?: string }; client_status?: Record<string, unknown> }[] }) {
            if (!Array.isArray(g?.presences)) return;
            for (const p of g.presences) recordClientStatus(p?.user?.id, p?.client_status);
        },
        PRESENCE_UPDATE(p: { user?: { id?: string }; client_status?: Record<string, unknown> }) {
            recordClientStatus(p?.user?.id, p?.client_status);
        },
    },

    gatewayBefore: {
        MESSAGE_CREATE(msg: Record<string, any>) {
            if (!settings.store.messages || !msg?.author?.id) return;
            if (!settings.store.showBots && msg.author.bot) return;
            const list = platforms.get(msg.author.id);
            if (!list || list.length === 0) return;
            const badges = platformBadges(list);
            if (!badges) return;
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
