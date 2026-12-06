const { OptionType, definePlugin, definePluginSettings, native } = equicord;

const SILENT_PING_FLAG = 1 << 12;

function parseIds(value: string): Set<string> {
    const out = new Set<string>();
    for (const part of value.split(",")) {
        const trimmed = part.trim();
        if (trimmed) out.add(trimmed);
    }
    return out;
}

const settings = definePluginSettings({
    guilds: {
        type: OptionType.STRING,
        description: "Guilds to let bypass (notified when pinged anywhere in guild)",
        default: "",
        placeholder: "Separate with commas",
    },
    channels: {
        type: OptionType.STRING,
        description: "Channels to let bypass (notified when pinged in that channel)",
        default: "",
        placeholder: "Separate with commas",
    },
    users: {
        type: OptionType.STRING,
        description: "Users to let bypass (notified for all messages sent in DMs)",
        default: "",
        placeholder: "Separate with commas",
    },
    allowOutsideOfDms: {
        type: OptionType.BOOLEAN,
        description: "Allow selected users to bypass status outside of DMs too (acts like a channel/guild bypass, but it's for all messages sent by the selected users)",
        default: false,
    },
    notificationSound: {
        type: OptionType.BOOLEAN,
        description: "Whether the notification sound should be played",
        default: true,
    },
    respectSilentPings: {
        type: OptionType.BOOLEAN,
        description: "Respect silent pings (@silent / suppress notifications)",
        default: true,
    },
    statusToUse: {
        type: OptionType.SELECT,
        description: "Status to use for whitelist",
        options: [
            { label: "Online", value: "online" },
            { label: "Idle", value: "idle" },
            { label: "Do Not Disturb", value: "dnd", default: true },
            { label: "Invisible", value: "invisible" },
        ],
    },
});

interface ChannelMeta {
    name?: string;
    parentId?: string;
    type?: number;
}

let selfId: string | null = null;
let selfStatus = "online";
const channelMeta = new Map<string, ChannelMeta>();
const userNames = new Map<string, string>();
const dmChannels = new Set<string>();

function recordChannel(ch: Record<string, any>): void {
    if (!ch || typeof ch.id !== "string") return;
    channelMeta.set(ch.id, {
        name: typeof ch.name === "string" ? ch.name : undefined,
        parentId: typeof ch.parent_id === "string" ? ch.parent_id : undefined,
        type: typeof ch.type === "number" ? ch.type : undefined,
    });
    if (ch.type === 1 || ch.type === 3) {
        dmChannels.add(ch.id);
    }
    if (Array.isArray(ch.recipients)) {
        for (const r of ch.recipients) {
            if (typeof r?.id === "string") {
                userNames.set(r.id, r.global_name || r.username || r.id);
            }
        }
    }
}

function formatBody(content: string, mentions: any[] | undefined): string {
    let text = content.replace(/<#(\d{17,20})>/g, (_m, id: string) => {
        const ch = channelMeta.get(id);
        return ch?.name ? `#${ch.name}` : `<#${id}>`;
    });
    if (Array.isArray(mentions)) {
        for (const u of mentions) {
            if (typeof u?.id === "string") {
                userNames.set(u.id, u.global_name || u.username || u.id);
            }
        }
    }
    text = text.replace(/<@!?(\d{17,20})>/g, (_m, id: string) => {
        const name = userNames.get(id);
        return name ? `@${name}` : `<@${id}>`;
    });
    return text;
}

definePlugin({
    name: "BypassStatus",
    description: "Still get notifications from specific sources when in do not disturb mode.",
    authors: [{ name: "Inbestigator", id: "761777382041714690" }],
    tags: ["Activity", "Customisation", "Notifications", "Servers"],
    settings,

    start() {
        selfId = null;
        selfStatus = "online";
        channelMeta.clear();
        userNames.clear();
        dmChannels.clear();
    },

    stop() {
        selfId = null;
        channelMeta.clear();
        userNames.clear();
        dmChannels.clear();
    },

    gateway: {
        READY(data: Record<string, any>) {
            if (typeof data?.user?.id === "string") selfId = data.user.id;
            if (Array.isArray(data?.sessions) && typeof data.sessions[0]?.status === "string") {
                selfStatus = data.sessions[0].status;
            }
            if (Array.isArray(data?.private_channels)) {
                for (const ch of data.private_channels) recordChannel(ch);
            }
            if (Array.isArray(data?.guilds)) {
                for (const g of data.guilds) {
                    if (Array.isArray(g?.channels)) {
                        for (const ch of g.channels) recordChannel(ch);
                    }
                }
            }
        },
        SESSIONS_REPLACE(data: { status?: string }[]) {
            if (Array.isArray(data) && typeof data[0]?.status === "string") {
                selfStatus = data[0].status;
            }
        },
        PRESENCE_UPDATE(data: { user?: { id?: string }; status?: string }) {
            if (selfId && data?.user?.id === selfId && typeof data.status === "string") {
                selfStatus = data.status;
            }
        },
        CHANNEL_CREATE(ch: Record<string, any>) {
            recordChannel(ch);
        },
        CHANNEL_UPDATE(ch: Record<string, any>) {
            recordChannel(ch);
        },
        GUILD_CREATE(g: { channels?: Record<string, any>[] }) {
            if (Array.isArray(g?.channels)) {
                for (const ch of g.channels) recordChannel(ch);
            }
        },
        MESSAGE_CREATE(msg: Record<string, any>) {
            if (!selfId || !msg || !msg.content || !msg.author?.id) return;
            if (msg.author.id === selfId) return;
            if (selfStatus !== settings.store.statusToUse) return;
            if (settings.store.respectSilentPings && (Number(msg.flags) & SILENT_PING_FLAG)) return;

            const guildId: string | undefined = typeof msg.guild_id === "string" ? msg.guild_id : undefined;
            const channelId: string = msg.channel_id;
            const mentioned =
                Boolean(msg.mention_everyone) ||
                (Array.isArray(msg.mentions) && msg.mentions.some((u: any) => u?.id === selfId));

            const guilds = parseIds(settings.store.guilds);
            const chans = parseIds(settings.store.channels);
            const users = parseIds(settings.store.users);

            const isDM = !guildId || dmChannels.has(channelId);
            let shouldNotify = false;
            if (((guildId && guilds.has(guildId)) || chans.has(channelId)) && mentioned) {
                shouldNotify = true;
            } else if (users.has(msg.author.id)) {
                if (isDM || (mentioned && settings.store.allowOutsideOfDms)) {
                    shouldNotify = true;
                }
            }

            if (!shouldNotify) return;

            const authorName = msg.author.global_name || msg.author.username || "Unknown";
            const ch = channelMeta.get(channelId);
            const parentName = ch?.parentId ? channelMeta.get(ch.parentId)?.name : undefined;
            const suffix = guildId
                ? ` (#${ch?.name ?? "channel"}${parentName ? `, ${parentName}` : ""})`
                : "";

            native.showToast?.(`${authorName}${suffix}: ${formatBody(msg.content, msg.mentions)}`);
        },
    },
});
