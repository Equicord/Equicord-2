const { OptionType, definePlugin, definePluginSettings } = equicord;

const SMALL_CAPS: Record<string, string> = {
    "ᴀ": "a", "ʙ": "b", "ᴄ": "c", "ᴅ": "d", "ᴇ": "e", "ꜰ": "f", "ɢ": "g", "ʜ": "h", "ɪ": "i", "ᴊ": "j",
    "ᴋ": "k", "ʟ": "l", "ᴍ": "m", "ɴ": "n", "ᴏ": "o", "ᴘ": "p", "ǫ": "q", "ʀ": "r", "ꜱ": "s", "ᴛ": "t",
    "ᴜ": "u", "ᴠ": "v", "ᴡ": "w", "x": "x", "ʏ": "y", "ᴢ": "z",
};

const settings = definePluginSettings({
    ignoredChannels: {
        type: OptionType.STRING,
        description: "Comma separated list of channel IDs to leave untouched.",
        default: "",
    },
});

function getIgnored(): Set<string> {
    const out = new Set<string>();
    for (const id of settings.store.ignoredChannels.split(",")) {
        const t = id.trim();
        if (t) out.add(t);
    }
    return out;
}

function computeClean(name: string, type: number): string {
    const separator = type === 2 || type === 4 ? " " : "-";
    const cleaned = name
        .normalize("NFKC")
        .replace(/[ᴀʙᴄᴅᴇꜰɢʜɪᴊᴋʟᴍɴᴏᴘǫʀꜱᴛᴜᴠᴡxʏᴢ]/g, m => SMALL_CAPS[m] ?? m)
        .replace(/[^ -~]?\p{Extended_Pictographic}[^ -~]?/gu, "")
        .replace(/-?\|-?/g, separator)
        .replace(/-?[^\p{Letter} -~]-?/gu, separator)
        .replace(/-+/g, "-")
        .replace(/(^-|-$)/g, "");
    return cleaned || name;
}

function cleanChannel(ch: any, ignored: Set<string>): boolean {
    if (!ch || typeof ch.id !== "string" || typeof ch.name !== "string" || !ch.name) return false;
    if (ignored.has(ch.id)) return false;
    const cleaned = computeClean(ch.name, Number(ch.type) || 0);
    if (cleaned !== ch.name) {
        ch.name = cleaned;
        return true;
    }
    return false;
}

definePlugin({
    name: "CleanChannelName",
    description: "Remove emoji and decoration from channel names. Reverts to the original while you're editing the channel.",
    authors: [{ name: "AutumnVN", id: "393694671383166998" }],
    tags: ["Appearance", "Customisation", "Chat", "Emotes", "Servers"],
    settings,

    gatewayBefore: {
        READY(data: any) {
            const ignored = getIgnored();
            let changed = false;
            if (Array.isArray(data?.guilds)) {
                for (const g of data.guilds) {
                    if (Array.isArray(g?.channels)) {
                        for (const ch of g.channels) {
                            if (cleanChannel(ch, ignored)) changed = true;
                        }
                    }
                }
            }
            if (changed) return data;
        },
        GUILD_CREATE(data: any) {
            const ignored = getIgnored();
            let changed = false;
            if (Array.isArray(data?.channels)) {
                for (const ch of data.channels) {
                    if (cleanChannel(ch, ignored)) changed = true;
                }
            }
            if (changed) return data;
        },
        CHANNEL_CREATE(data: any) {
            if (cleanChannel(data, getIgnored())) return data;
        },
        CHANNEL_UPDATE(data: any) {
            if (cleanChannel(data, getIgnored())) return data;
        },
    },
});
