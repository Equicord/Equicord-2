const { OptionType, definePlugin, definePluginSettings, native } = equicord;

const settings = definePluginSettings({
    friendDirectMessages: {
        type: OptionType.BOOLEAN,
        description: "Recieve notifications in your friends' DMs when they join a voice channel",
        default: true,
    },
    friendDirectMessagesShowMembers: {
        type: OptionType.BOOLEAN,
        description: "Show a list of other members in the voice channel when recieving a DM notification of your friend joining a voice channel",
        default: true,
    },
    friendDirectMessagesShowMemberCount: {
        type: OptionType.BOOLEAN,
        description: "Show the count of other members in the voice channel when recieving a DM notification of your friend joining a voice channel",
        default: false,
    },
    friendDirectMessagesSelf: {
        type: OptionType.BOOLEAN,
        description: "Recieve notifications in your friends' DMs even if you are in the same voice channel as them",
        default: false,
    },
    friendDirectMessagesSilent: {
        type: OptionType.BOOLEAN,
        description: "Join messages in your friends DMs will be silent",
        default: false,
    },
    allowedFriends: {
        type: OptionType.STRING,
        description: "Comma or space separated list of friends' user IDs you want to recieve join messages from",
        default: "",
    },
    ignoredFriends: {
        type: OptionType.STRING,
        description: "Comma or space separated list of friends' user IDs you do NOT want to recieve join messages from",
        default: "",
    },
    ignoreBlockedUsers: {
        type: OptionType.BOOLEAN,
        description: "Do not send messages about blocked users joining/leaving/moving voice channels",
        default: true,
    },
});

let selfId: string | null = null;
let selfVoiceChannel: string | null = null;
const friends = new Set<string>();
const blocked = new Set<string>();
const userVoiceChannel = new Map<string, string>();
const channelNames = new Map<string, string>();
const userNames = new Map<string, string>();

function parseList(raw: string): string[] {
    return raw.split(/[,\s]+/).map(s => s.trim()).filter(Boolean);
}

function isFriendAllowlisted(userId: string): boolean {
    if (!friends.has(userId)) return false;
    const ignored = parseList(settings.store.ignoredFriends);
    if (ignored.includes(userId)) return false;
    const allowed = parseList(settings.store.allowedFriends);
    if (allowed.length === 0) return true;
    return allowed.includes(userId);
}

function humanJoin(items: string[]): string {
    if (items.length <= 1) return items[0] ?? "";
    if (items.length === 2) return `${items[0]} and ${items[1]}`;
    return `${items.slice(0, -1).join(", ")}, and ${items[items.length - 1]}`;
}

function recordGuild(g: Record<string, any>): void {
    if (Array.isArray(g?.channels)) {
        for (const ch of g.channels) {
            if (typeof ch?.id === "string" && typeof ch?.name === "string") {
                channelNames.set(ch.id, ch.name);
            }
        }
    }
    if (Array.isArray(g?.voice_states)) {
        for (const vs of g.voice_states) {
            if (typeof vs?.user_id === "string" && typeof vs?.channel_id === "string") {
                userVoiceChannel.set(vs.user_id, vs.channel_id);
                if (vs.user_id === selfId) selfVoiceChannel = vs.channel_id;
            }
        }
    }
    if (Array.isArray(g?.members)) {
        for (const m of g.members) {
            if (typeof m?.user?.id === "string") {
                userNames.set(m.user.id, m.user.global_name || m.user.username || m.user.id);
            }
        }
    }
}

definePlugin({
    name: "VoiceJoinMessages",
    description: "Recieve client-side ephemeral messages when your friends join voice channels",
    authors: [
        { name: "Sqaaakoi", id: "259558259491340288" },
        { name: "thororen", id: "848339671629299742" },
    ],
    tags: ["Servers", "Utility", "Voice"],
    settings,

    stop() {
        selfId = null;
        selfVoiceChannel = null;
        friends.clear();
        blocked.clear();
        userVoiceChannel.clear();
        channelNames.clear();
        userNames.clear();
    },

    gateway: {
        READY(data: Record<string, any>) {
            if (typeof data?.user?.id === "string") selfId = data.user.id;
            friends.clear();
            blocked.clear();
            if (Array.isArray(data?.relationships)) {
                for (const rel of data.relationships) {
                    const id = rel?.id ?? rel?.user?.id;
                    if (typeof id !== "string") continue;
                    if (rel.type === 1) friends.add(id);
                    else if (rel.type === 2) blocked.add(id);
                    if (rel.user) {
                        userNames.set(id, rel.user.global_name || rel.user.username || id);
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
        CHANNEL_CREATE(ch: { id?: string; name?: string }) {
            if (typeof ch?.id === "string" && typeof ch?.name === "string") {
                channelNames.set(ch.id, ch.name);
            }
        },
        RELATIONSHIP_ADD(rel: { id?: string; type?: number; user?: { id?: string; username?: string; global_name?: string } }) {
            const id = rel?.id ?? rel?.user?.id;
            if (typeof id !== "string") return;
            friends.delete(id);
            blocked.delete(id);
            if (rel.type === 1) friends.add(id);
            else if (rel.type === 2) blocked.add(id);
            if (rel.user) userNames.set(id, rel.user.global_name || rel.user.username || id);
        },
        RELATIONSHIP_REMOVE(rel: { id?: string; user?: { id?: string } }) {
            const id = rel?.id ?? rel?.user?.id;
            if (typeof id === "string") {
                friends.delete(id);
                blocked.delete(id);
            }
        },
        VOICE_STATE_UPDATE(vs: { user_id?: string; channel_id?: string | null; member?: { user?: { username?: string; global_name?: string } } }) {
            const userId = vs?.user_id;
            if (typeof userId !== "string") return;
            const channelId = typeof vs.channel_id === "string" ? vs.channel_id : null;
            const oldChannelId = userVoiceChannel.get(userId) ?? null;

            if (vs.member?.user) {
                userNames.set(userId, vs.member.user.global_name || vs.member.user.username || userId);
            }

            if (channelId) userVoiceChannel.set(userId, channelId);
            else userVoiceChannel.delete(userId);

            if (userId === selfId) {
                selfVoiceChannel = channelId;
                return;
            }
            if (settings.store.ignoreBlockedUsers && blocked.has(userId)) return;
            if (oldChannelId === channelId) return;

            if (settings.store.friendDirectMessages && !oldChannelId && channelId && isFriendAllowlisted(userId)) {
                if (selfVoiceChannel === channelId && !settings.store.friendDirectMessagesSelf) return;

                let extra = "";
                if (settings.store.friendDirectMessagesShowMembers || settings.store.friendDirectMessagesShowMemberCount) {
                    const others: string[] = [];
                    for (const [uid, cid] of userVoiceChannel.entries()) {
                        if (cid === channelId && uid !== userId) {
                            others.push(userNames.get(uid) ?? uid);
                        }
                    }
                    if (others.length === 0) {
                        extra = ", nobody else is in the voice channel";
                    } else {
                        if (settings.store.friendDirectMessagesShowMemberCount) {
                            extra += ` with ${others.length} other member${others.length === 1 ? "" : "s"}`;
                        }
                        if (settings.store.friendDirectMessagesShowMembers) {
                            extra += settings.store.friendDirectMessagesShowMemberCount ? ", " : " with ";
                            extra += humanJoin(others);
                        }
                    }
                }

                const who = userNames.get(userId) ?? userId;
                const chName = channelNames.get(channelId) ?? channelId;
                native.showToast?.(`${who} joined voice channel #${chName}${extra}`);
            }
        },
    },
});
