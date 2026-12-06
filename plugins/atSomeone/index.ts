const { definePlugin } = equicord;

const channelGuild = new Map<string, string>();
const dmRecipients = new Map<string, Set<string>>();
const guildMembers = new Map<string, Set<string>>();
const channelSpeakers = new Map<string, Set<string>>();
let selfId: string | null = null;

function addToSet(map: Map<string, Set<string>>, key: string, value: string): void {
    let set = map.get(key);
    if (!set) {
        set = new Set();
        map.set(key, set);
    }
    set.add(value);
}

function recordChannel(ch: Record<string, any>, guildId?: string): void {
    if (!ch || typeof ch.id !== "string") return;
    const gid = typeof ch.guild_id === "string" ? ch.guild_id : guildId;
    if (gid) channelGuild.set(ch.id, gid);
    if (Array.isArray(ch.recipients)) {
        for (const r of ch.recipients) {
            const id = typeof r === "string" ? r : r?.id;
            if (typeof id === "string") addToSet(dmRecipients, ch.id, id);
        }
    }
    if (Array.isArray(ch.recipient_ids)) {
        for (const id of ch.recipient_ids) {
            if (typeof id === "string") addToSet(dmRecipients, ch.id, id);
        }
    }
}

function recordGuild(g: Record<string, any>): void {
    if (!g || typeof g.id !== "string") return;
    if (Array.isArray(g.channels)) {
        for (const ch of g.channels) recordChannel(ch, g.id);
    }
    if (Array.isArray(g.members)) {
        for (const m of g.members) {
            const uid = m?.user?.id ?? m?.user_id;
            if (typeof uid === "string") addToSet(guildMembers, g.id, uid);
        }
    }
}

function pickRandomUser(channelId: string): string | null {
    const guildId = channelGuild.get(channelId);
    let pool: string[] = [];

    if (guildId) {
        const members = guildMembers.get(guildId);
        if (members && members.size > 0) pool = Array.from(members);
    } else {
        const recipients = dmRecipients.get(channelId);
        if (recipients && recipients.size > 0) pool = Array.from(recipients);
    }

    if (pool.length === 0) {
        const speakers = channelSpeakers.get(channelId);
        if (speakers && speakers.size > 0) pool = Array.from(speakers);
    }

    if (pool.length === 0 && selfId) pool = [selfId];
    if (pool.length === 0) return null;

    return pool[Math.floor(Math.random() * pool.length)];
}

definePlugin({
    name: "AtSomeone",
    description: "Mention someone randomly",
    authors: [{ name: "Joona", id: "297410829589020673" }],
    tags: ["Chat", "Fun"],

    stop() {
        channelGuild.clear();
        dmRecipients.clear();
        guildMembers.clear();
        channelSpeakers.clear();
        selfId = null;
    },

    gateway: {
        READY(data: Record<string, any>) {
            if (typeof data?.user?.id === "string") selfId = data.user.id;
            if (Array.isArray(data?.private_channels)) {
                for (const ch of data.private_channels) recordChannel(ch);
            }
            if (Array.isArray(data?.guilds)) {
                for (const g of data.guilds) recordGuild(g);
            }
        },
        GUILD_CREATE(g: Record<string, any>) {
            recordGuild(g);
        },
        CHANNEL_CREATE(ch: Record<string, any>) {
            recordChannel(ch);
        },
        GUILD_MEMBER_ADD(data: { guild_id?: string; user?: { id?: string } }) {
            if (typeof data?.guild_id === "string" && typeof data?.user?.id === "string") {
                addToSet(guildMembers, data.guild_id, data.user.id);
            }
        },
        MESSAGE_CREATE(msg: { channel_id?: string; guild_id?: string; author?: { id?: string } }) {
            if (typeof msg?.channel_id !== "string" || typeof msg?.author?.id !== "string") return;
            addToSet(channelSpeakers, msg.channel_id, msg.author.id);
            if (typeof msg.guild_id === "string") {
                channelGuild.set(msg.channel_id, msg.guild_id);
                addToSet(guildMembers, msg.guild_id, msg.author.id);
            }
        },
    },

    onBeforeMessageSend(channelId, message) {
        if (!message.content || !message.content.includes("@someone")) return;
        message.content = message.content.replace(/@someone/g, () => {
            const uid = pickRandomUser(channelId);
            return uid ? `<@${uid}>` : "@someone";
        });
    },
});
