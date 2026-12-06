const { OptionType, definePlugin, definePluginSettings } = equicord;

const settings = definePluginSettings({
    globalMention: {
        type: OptionType.BOOLEAN,
        description: "Mention users from any server, not just the current one",
        default: false,
        restartNeeded: true,
    },
    onlyDMUsers: {
        type: OptionType.BOOLEAN,
        description: "Only show users you've had DMs with",
        default: false,
        restartNeeded: true,
    },
});

const channelToGuild = new Map<string, string>();
const dmUsers = new Map<string, string>(); // lower username -> id
const globalUsers = new Map<string, string>(); // lower username -> id
const guildUsers = new Map<string, Map<string, string>>(); // guildId -> (lower username/nick -> id)

function indexUser(target: Map<string, string>, id: unknown, username: unknown, globalName?: unknown, nick?: unknown): void {
    if (typeof id !== "string") return;
    if (typeof username === "string" && username) target.set(username.toLowerCase(), id);
    if (typeof globalName === "string" && globalName) target.set(globalName.toLowerCase(), id);
    if (typeof nick === "string" && nick) target.set(nick.toLowerCase(), id);
}

function recordGuild(g: Record<string, any>): void {
    if (typeof g?.id !== "string") return;
    if (Array.isArray(g.channels)) {
        for (const ch of g.channels) {
            if (typeof ch?.id === "string") channelToGuild.set(ch.id, g.id);
        }
    }
    let map = guildUsers.get(g.id);
    if (!map) {
        map = new Map();
        guildUsers.set(g.id, map);
    }
    if (Array.isArray(g.members)) {
        for (const m of g.members) {
            if (m?.user) {
                indexUser(map, m.user.id, m.user.username, m.user.global_name, m.nick);
                indexUser(globalUsers, m.user.id, m.user.username, m.user.global_name);
            }
        }
    }
}

definePlugin({
    name: "UniversalMention",
    description: "Mention any user, regardless of channel access.",
    authors: [{ name: "justjxke", id: "852558183087472640" }],
    tags: ["Chat", "Servers", "Utility"],
    settings,

    stop() {
        channelToGuild.clear();
        dmUsers.clear();
        globalUsers.clear();
        guildUsers.clear();
    },

    gateway: {
        READY(data: Record<string, any>) {
            if (Array.isArray(data?.users)) {
                for (const u of data.users) indexUser(globalUsers, u?.id, u?.username, u?.global_name);
            }
            if (Array.isArray(data?.private_channels)) {
                for (const ch of data.private_channels) {
                    if (!Array.isArray(ch?.recipients)) continue;
                    for (const u of ch.recipients) {
                        indexUser(dmUsers, u?.id, u?.username, u?.global_name);
                        indexUser(globalUsers, u?.id, u?.username, u?.global_name);
                    }
                }
            }
            if (Array.isArray(data?.guilds)) {
                for (const g of data.guilds) recordGuild(g);
            }
        },
        GUILD_CREATE(g: Record<string, any>) {
            recordGuild(g);
        },
    },

    onBeforeMessageSend(channelId, message) {
        if (typeof message.content !== "string" || !message.content.includes("@")) return;
        const guildId = channelToGuild.get(channelId);
        const currentGuildMap = guildId ? guildUsers.get(guildId) : undefined;

        message.content = message.content.replace(/(^|\s)@([a-zA-Z0-9._-]{2,32})\b/g, (full, lead: string, name: string) => {
            const key = name.toLowerCase();
            if (key === "everyone" || key === "here" || key === "someone" || key === "time") return full;
            let userId: string | undefined;
            if (settings.store.onlyDMUsers) {
                userId = dmUsers.get(key);
            } else if (settings.store.globalMention) {
                userId = currentGuildMap?.get(key) ?? dmUsers.get(key) ?? globalUsers.get(key);
            } else {
                userId = currentGuildMap?.get(key) ?? dmUsers.get(key);
            }
            return userId ? `${lead}<@${userId}>` : full;
        });
    },
});
