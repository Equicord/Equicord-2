const { OptionType, definePlugin, definePluginSettings, stores, messages } = equicord;

const VIEW_CHANNEL = 1n << 10n;
const DISCORD_EPOCH = 1420070400000n;

const ShowMode = {
    LockIcon: 0,
    LockIconRight: 1,
    EyeIconRight: 2,
} as const;

const ChannelStyle = {
    Classic: 0,
    Muted: 1,
} as const;

const ChannelFilter = {
    All: 0,
    VoiceChannels: 1,
    VoiceChannelsWithUsers: 2,
} as const;

const settings = definePluginSettings({
    channelFilter: {
        description: "Which hidden channels to show. Other hidden channels only show their name and topic if Discord didn't hide them, but in voice channels you can still see who's connected.",
        type: OptionType.SELECT,
        options: [
            { label: "All hidden channels", value: ChannelFilter.All, default: true },
            { label: "Only voice and stage channels", value: ChannelFilter.VoiceChannels },
            { label: "Only voice and stage channels with users connected", value: ChannelFilter.VoiceChannelsWithUsers },
        ],
        restartNeeded: true,
    },
    channelStyle: {
        description: "The style used to display hidden channels.",
        type: OptionType.SELECT,
        options: [
            { label: "Classic", value: ChannelStyle.Classic, default: true },
            { label: "Muted", value: ChannelStyle.Muted },
        ],
        restartNeeded: true,
    },
    showMode: {
        description: "The mode used to display hidden channels.",
        type: OptionType.SELECT,
        options: [
            { label: "Lock Icon replacing channel icon", value: ShowMode.LockIcon, default: true },
            { label: "Eye icon on the right", value: ShowMode.EyeIconRight },
            { label: "Lock icon on the right", value: ShowMode.LockIconRight },
        ],
        restartNeeded: true,
    },
});

const hiddenChannelIds = new Map<string, string>(); // channelId -> guildId

function isVoiceChannel(type: unknown): boolean {
    return type === 2 || type === 13;
}

function isPrivateChannel(type: unknown): boolean {
    return type === 1 || type === 3;
}

function revealChannel(ch: Record<string, any>, guildId?: string, occupiedChannels?: Set<string>): boolean {
    if (!ch || isPrivateChannel(ch.type) || !Array.isArray(ch.permission_overwrites)) return false;
    const isVoice = isVoiceChannel(ch.type);
    const filter = Number(settings.store.channelFilter) || ChannelFilter.All;
    if (filter === ChannelFilter.VoiceChannels && !isVoice) return false;
    if (filter === ChannelFilter.VoiceChannelsWithUsers) {
        if (!isVoice) return false;
        const chId = String(ch.id ?? "");
        const hasUsers = occupiedChannels
            ? occupiedChannels.has(chId)
            : stores.voiceChannelUsers(chId).length > 0;
        if (!hasUsers) return false;
    }

    let wasHidden = false;
    for (const ow of ch.permission_overwrites) {
        if (!ow) continue;
        try {
            const deny = BigInt(ow.deny ?? "0");
            if ((deny & VIEW_CHANNEL) !== 0n) {
                ow.deny = (deny & ~VIEW_CHANNEL).toString();
                wasHidden = true;
            }
        } catch {}
    }

    if (wasHidden) {
        const id = String(ch.id ?? "");
        const gId = String(guildId ?? ch.guild_id ?? "");
        if (id && gId) hiddenChannelIds.set(id, gId);
        if (typeof ch.name === "string" && !ch.name.includes("🔒") && !ch.name.includes("👁")) {
            const mode = Number(settings.store.showMode) || ShowMode.LockIcon;
            ch.name = mode === ShowMode.LockIcon
                ? `🔒-${ch.name}`
                : mode === ShowMode.EyeIconRight
                    ? `${ch.name}-👁`
                    : `${ch.name}-🔒`;
        }
    }
    return wasHidden;
}

function patchGuild(g: Record<string, any>): boolean {
    if (!Array.isArray(g?.channels)) return false;
    const occupied = new Set<string>();
    if (Array.isArray(g.voice_states)) {
        for (const vs of g.voice_states) {
            if (typeof vs?.channel_id === "string") occupied.add(vs.channel_id);
        }
    }
    let changed = false;
    for (const ch of g.channels) {
        if (revealChannel(ch, g.id, occupied)) changed = true;
    }
    return changed;
}

function snowflakeDate(id: string): string {
    try {
        const ms = Number((BigInt(id) >> 22n) + DISCORD_EPOCH);
        return new Date(ms).toLocaleDateString();
    } catch {
        return "Unknown";
    }
}

definePlugin({
    name: "ShowHiddenChannels",
    description: "Shows hidden channels. Discord heavily limited this functionality. More info in the plugin settings.",
    authors: [
        { name: "BigDuck", id: "1024588272623681609" },
        { name: "Average React Enjoyer", id: "1004904120056029256" },
        { name: "D3SOX", id: "201052085641281538" },
        { name: "V", id: "343383572805058560" },
        { name: "Nuckyz", id: "235834946571337729" },
        { name: "Nickyux", id: "427146305651998721" },
        { name: "rini", id: "0" },
        { name: "Oggetto", id: "619203349954166804" },
    ],
    tags: ["Servers", "Utility"],
    settings,

    stop() {
        hiddenChannelIds.clear();
    },

    gatewayBefore: {
        READY(data: Record<string, any>) {
            if (!Array.isArray(data?.guilds)) return;
            let changed = false;
            for (const g of data.guilds) {
                if (patchGuild(g)) changed = true;
            }
            if (changed) return data;
        },
        GUILD_CREATE(g: Record<string, any>) {
            if (patchGuild(g)) return g;
        },
        CHANNEL_CREATE(ch: Record<string, any>) {
            if (revealChannel(ch)) return ch;
        },
        CHANNEL_UPDATE(ch: Record<string, any>) {
            if (revealChannel(ch)) return ch;
        },
    },

    commands: [
        {
            name: "hiddenchannels",
            description: "List revealed hidden channels and their details in the current server",
            usage: "/hiddenchannels [guildId]",
            execute(ctx) {
                const guildId = ctx.args[0] || stores.channel(ctx.channelId)?.guild_id;
                if (!guildId) {
                    messages.sendBotMessage(ctx.channelId, "Run this inside a server or pass a guild ID.");
                    return { cancel: true };
                }
                const channels = stores.channels(guildId).filter(ch => hiddenChannelIds.has(String(ch?.id ?? "")));
                if (!channels.length) {
                    messages.sendBotMessage(ctx.channelId, "No revealed hidden channels cached in this server.");
                    return { cancel: true };
                }
                const lines = channels.slice(0, 25).map(ch => {
                    const extra: string[] = [`created ${snowflakeDate(String(ch.id))}`];
                    if (isVoiceChannel(ch.type)) {
                        const connected = stores.voiceChannelUsers(String(ch.id)).length;
                        if (connected > 0) extra.push(`${connected} connected`);
                    }
                    if (ch.topic) extra.push(`topic: ${String(ch.topic).slice(0, 60)}`);
                    return `• ${ch.name || ch.id} (${extra.join(", ")})`;
                });
                messages.sendBotMessage(ctx.channelId, `Hidden channels (${channels.length}):\n${lines.join("\n")}`);
                return { cancel: true };
            },
        },
    ],
});
