const { OptionType, definePlugin, definePluginSettings, stores, messages } = equicord;

const IndicatorMode = {
    Dots: 1,
    Avatars: 2,
} as const;

const settings = definePluginSettings({
    includeCurrentChannel: {
        type: OptionType.BOOLEAN,
        description: "Whether to show the typing indicator for the currently selected channel",
        default: true,
    },
    includeMutedChannels: {
        type: OptionType.BOOLEAN,
        description: "Whether to show the typing indicator for muted channels.",
        default: false,
    },
    includeIgnoredUsers: {
        type: OptionType.BOOLEAN,
        description: "Whether to show the typing indicator for ignored users.",
        default: false,
    },
    includeBlockedUsers: {
        type: OptionType.BOOLEAN,
        description: "Whether to show the typing indicator for blocked users.",
        default: false,
    },
    indicatorMode: {
        type: OptionType.SELECT,
        description: "How should the indicator be displayed?",
        options: [
            { label: "Avatars and animated dots", value: IndicatorMode.Dots | IndicatorMode.Avatars, default: true },
            { label: "Animated dots", value: IndicatorMode.Dots },
            { label: "Avatars", value: IndicatorMode.Avatars },
        ],
    },
});

const TYPING_TTL_MS = 10_000;
const typingMap = new Map<string, Map<string, number>>();

definePlugin({
    name: "TypingIndicator",
    description: "Adds an indicator if someone is typing on a channel.",
    tags: ["Notifications", "Appearance", "Servers"],
    authors: [
        { name: "Nuckyz", id: "235834946571337729" },
        { name: "fawn", id: "336678828233588736" },
        { name: "Sqaaakoi", id: "259558259491340288" },
    ],
    settings,

    stop() {
        typingMap.clear();
    },

    gateway: {
        TYPING_START(data: Record<string, any>) {
            const cid = data?.channel_id ? String(data.channel_id) : "";
            const uid = data?.user_id ? String(data.user_id) : "";
            if (!cid || !uid) return;
            if (!settings.store.includeBlockedUsers && stores.relationship(uid)?.type === 2) return;
            let users = typingMap.get(cid);
            if (!users) {
                users = new Map();
                typingMap.set(cid, users);
            }
            users.set(uid, Date.now() + TYPING_TTL_MS);
        },
        MESSAGE_CREATE(data: Record<string, any>) {
            const cid = data?.channel_id ? String(data.channel_id) : "";
            const uid = data?.author?.id ? String(data.author.id) : "";
            typingMap.get(cid)?.delete(uid);
        },
    },

    commands: [
        {
            name: "whostyping",
            description: "List users currently typing in this channel (or all tracked channels)",
            usage: "/whostyping [channelId]",
            execute(ctx) {
                const cid = ctx.args[0] || ctx.channelId;
                const now = Date.now();
                const users = typingMap.get(cid);
                const active: string[] = [];
                if (users) {
                    for (const [uid, exp] of users.entries()) {
                        if (exp < now) users.delete(uid);
                        else active.push(stores.user(uid)?.global_name || stores.user(uid)?.username || uid);
                    }
                }
                messages.sendBotMessage(
                    ctx.channelId,
                    active.length ? `Currently typing in <#${cid}>: ${active.join(", ")}` : `Nobody is currently typing in <#${cid}>.`,
                );
                return { cancel: true };
            },
        },
    ],
});
