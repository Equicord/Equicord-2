const { OptionType, definePlugin, definePluginSettings } = equicord;

const settings = definePluginSettings({
    userList: {
        description: "List of user ids to allow or exempt pings for (separated by commas or spaces)",
        type: OptionType.STRING,
        default: "1234567890123445,1234567890123445",
    },
    roleList: {
        description: "List of role ids to allow or exempt pings for (separated by commas or spaces)",
        type: OptionType.STRING,
        default: "1234567890123445,1234567890123445",
    },
    shouldPingListed: {
        description: "Behaviour",
        type: OptionType.SELECT,
        options: [
            { label: "Do not ping the listed users / roles", value: false },
            { label: "Only ping the listed users / roles", value: true, default: true },
        ],
    },
    inverseShiftReply: {
        description: "Invert Discord's shift replying behaviour (enable to make shift reply mention user)",
        type: OptionType.BOOLEAN,
        default: false,
    },
    dmMentionToggle: {
        description: "Show the reply mention toggle in DMs and group DMs",
        type: OptionType.BOOLEAN,
        default: true,
    },
});

const MAX_CACHE = 2000;
const msgAuthors = new Map<string, { authorId: string; guildId?: string }>();
const memberRoles = new Map<string, string[]>();

function cacheMessage(id: unknown, authorId: unknown, guildId: unknown): void {
    if (typeof id !== "string" || typeof authorId !== "string") return;
    if (msgAuthors.size >= MAX_CACHE) {
        const first = msgAuthors.keys().next().value;
        if (first !== undefined) msgAuthors.delete(first);
    }
    msgAuthors.set(id, {
        authorId,
        guildId: typeof guildId === "string" ? guildId : undefined,
    });
}

function recordMember(guildId: string, userId: string, roles: unknown): void {
    if (!Array.isArray(roles)) return;
    memberRoles.set(`${guildId}:${userId}`, roles.map(String));
}

function shouldMention(authorId: string, guildId?: string): boolean {
    let isListed = settings.store.userList.includes(authorId);
    if (guildId && !isListed) {
        const roles = memberRoles.get(`${guildId}:${authorId}`);
        if (roles && roles.some(role => settings.store.roleList.includes(role))) {
            isListed = true;
        }
    }
    return settings.store.shouldPingListed ? isListed : !isListed;
}

definePlugin({
    name: "NoReplyMention",
    description: "Disables reply pings by default",
    authors: [
        { name: "DustyAngel47", id: "714583473804935238" },
        { name: "rae", id: "1398136199503282277" },
        { name: "pylix", id: "492949202121261067" },
        { name: "outfoxxed", id: "837425748435796060" },
        { name: "Rockykln", id: "722068753617125466" },
    ],
    tags: ["Chat", "Notifications"],
    settings,

    stop() {
        msgAuthors.clear();
        memberRoles.clear();
    },

    gateway: {
        READY(data: { guilds?: { id?: string; members?: { user?: { id?: string }; roles?: unknown }[] }[] }) {
            if (Array.isArray(data?.guilds)) {
                for (const g of data.guilds) {
                    if (typeof g?.id !== "string" || !Array.isArray(g.members)) continue;
                    for (const m of g.members) {
                        if (typeof m?.user?.id === "string") recordMember(g.id, m.user.id, m.roles);
                    }
                }
            }
        },
        GUILD_CREATE(g: { id?: string; members?: { user?: { id?: string }; roles?: unknown }[] }) {
            if (typeof g?.id !== "string" || !Array.isArray(g.members)) return;
            for (const m of g.members) {
                if (typeof m?.user?.id === "string") recordMember(g.id, m.user.id, m.roles);
            }
        },
        GUILD_MEMBER_UPDATE(m: { guild_id?: string; user?: { id?: string }; roles?: unknown }) {
            if (typeof m?.guild_id === "string" && typeof m?.user?.id === "string") {
                recordMember(m.guild_id, m.user.id, m.roles);
            }
        },
        MESSAGE_CREATE(msg: Record<string, any>) {
            cacheMessage(msg?.id, msg?.author?.id, msg?.guild_id);
            if (typeof msg?.guild_id === "string" && typeof msg?.author?.id === "string" && msg?.member?.roles) {
                recordMember(msg.guild_id, msg.author.id, msg.member.roles);
            }
        },
    },

    onBeforeRestRequest(req) {
        if (req.method !== "POST" || !req.body || typeof req.body !== "object") return;
        if (!/^\/channels\/\d+\/messages$/.test(req.url)) return;
        const refId: unknown = req.body.message_reference?.message_id;
        if (typeof refId !== "string" || !refId) return;

        const target = msgAuthors.get(refId);
        const ping = target ? shouldMention(target.authorId, target.guildId) : !settings.store.shouldPingListed;

        if (!req.body.allowed_mentions || typeof req.body.allowed_mentions !== "object") {
            req.body.allowed_mentions = { parse: ["users", "roles", "everyone"] };
        }
        req.body.allowed_mentions.replied_user = ping;
    },
});
