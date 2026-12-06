const { OptionType, definePlugin, definePluginSettings } = equicord;

const EPHEMERAL = 64;
const VENBOT_USER_ID = "1017176847865352332";
const EQUIBOT_USER_ID = "1274814807861559398";
const VC_SUPPORT_CATEGORY_ID = "1026515880080842772";
const SUPPORT_CHANNEL_ID = "1297590739911573585";
const MAX_CACHE = 2000;

const settings = definePluginSettings({
    deleteStyle: {
        type: OptionType.SELECT,
        description: "The style of deleted messages",
        default: "text",
        options: [
            { label: "Red text", value: "text", default: true },
            { label: "Red overlay", value: "overlay" },
        ],
    },
    logDeletes: {
        type: OptionType.BOOLEAN,
        description: "Whether to log deleted messages",
        default: true,
    },
    collapseDeleted: {
        type: OptionType.BOOLEAN,
        description: "Whether to collapse deleted messages, similar to blocked messages",
        default: false,
    },
    logEdits: {
        type: OptionType.BOOLEAN,
        description: "Whether to log edited messages",
        default: true,
    },
    logDeletedAttachments: {
        type: OptionType.BOOLEAN,
        description: "Whether to log deleted attachments",
        default: true,
    },
    inlineEdits: {
        type: OptionType.BOOLEAN,
        description: "Whether to display edit history as part of message content",
        default: true,
    },
    ignoreBots: {
        type: OptionType.BOOLEAN,
        description: "Whether to ignore messages by bots",
        default: true,
    },
    ignoreSelf: {
        type: OptionType.BOOLEAN,
        description: "Whether to ignore messages by yourself",
        default: false,
    },
    ignoreSelfEdits: {
        type: OptionType.BOOLEAN,
        description: "Whether to ignore edits by yourself",
        default: false,
    },
    ignoreUsers: {
        type: OptionType.STRING,
        description: "Comma-separated list of user IDs to ignore",
        default: "",
    },
    ignoreChannels: {
        type: OptionType.STRING,
        description: "Comma-separated list of channel IDs to ignore",
        default: "",
    },
    ignoreGuilds: {
        type: OptionType.STRING,
        description: "Comma-separated list of guild IDs to ignore",
        default: "",
    },
    showEditDiffs: {
        type: OptionType.BOOLEAN,
        description: "Show visual differences between edited message versions",
        default: false,
        onChange: (value: boolean) => {
            if (!value && settings.store.separatedDiffs) {
                settings.store.separatedDiffs = false;
            }
        },
    },
    separatedDiffs: {
        type: OptionType.BOOLEAN,
        description: "Separate addition and removals in diffs for a more readable differential",
        default: false,
    },
});

interface CachedMessage {
    id: string;
    channelId: string;
    guildId?: string;
    authorId?: string;
    authorBot: boolean;
    flags: number;
    content: string;
    history: string[];
    attachments: any[];
}

interface ChannelMeta {
    guildId?: string;
    parentId?: string;
}

let selfId: string | null = null;
const cache = new Map<string, CachedMessage>();
const nonces = new Map<string, string>();
const channels = new Map<string, ChannelMeta>();

function hasId(list: string, id: string | undefined): boolean {
    if (!list || !id) return false;
    return list.split(",").some(item => item.trim() === id);
}

function recordChannel(ch: Record<string, any>, guildId?: string): void {
    if (!ch || typeof ch.id !== "string") return;
    channels.set(ch.id, {
        guildId: typeof ch.guild_id === "string" ? ch.guild_id : guildId,
        parentId: typeof ch.parent_id === "string" ? ch.parent_id : undefined,
    });
}

function putCached(msg: CachedMessage): void {
    if (cache.size >= MAX_CACHE) {
        const oldest = cache.keys().next().value;
        if (oldest !== undefined) cache.delete(oldest);
    }
    cache.set(msg.id, msg);
}

function shouldIgnore(msg: { authorId?: string; authorBot?: boolean; channelId: string; guildId?: string; flags?: number }, isEdit: boolean): boolean {
    if (isEdit ? !settings.store.logEdits : !settings.store.logDeletes) return true;
    if (((msg.flags ?? 0) & EPHEMERAL) === EPHEMERAL) return true;
    if (settings.store.ignoreBots && msg.authorBot) return true;
    if (selfId && settings.store.ignoreSelf && msg.authorId === selfId) return true;
    if (selfId && isEdit && settings.store.ignoreSelfEdits && msg.authorId === selfId) return true;
    if (hasId(settings.store.ignoreUsers, msg.authorId)) return true;

    const meta = channels.get(msg.channelId);
    const guildId = msg.guildId ?? meta?.guildId;
    const parentId = meta?.parentId;

    if (hasId(settings.store.ignoreChannels, msg.channelId)) return true;
    if (hasId(settings.store.ignoreChannels, parentId)) return true;
    if (hasId(settings.store.ignoreGuilds, guildId)) return true;
    if (msg.authorId === VENBOT_USER_ID && parentId === VC_SUPPORT_CATEGORY_ID) return true;
    if (msg.authorId === EQUIBOT_USER_ID && msg.channelId === SUPPORT_CHANNEL_ID) return true;

    return false;
}

definePlugin({
    name: "MessageLogger",
    description: "Temporarily logs deleted and edited messages.",
    authors: [
        { name: "rushii", id: "295190422244950017" },
        { name: "V", id: "343383572805058560" },
        { name: "AutumnVN", id: "393694671383166998" },
        { name: "Nickyux", id: "427146305651998721" },
        { name: "Kyuuhachi", id: "236588665420251137" },
        { name: "sadan", id: "521819891141967883" },
        { name: "justjxke", id: "852558183087472640" },
        { name: "f3tch", id: "1016388460929626174" },
    ],
    tags: ["Chat", "Utility"],
    settings,

    start() {
        cache.clear();
        nonces.clear();
        channels.clear();
    },

    stop() {
        cache.clear();
        nonces.clear();
        channels.clear();
        selfId = null;
    },

    gateway: {
        READY(data: { user?: { id?: string }; guilds?: { id?: string; channels?: Record<string, any>[] }[] }) {
            if (typeof data?.user?.id === "string") selfId = data.user.id;
            if (Array.isArray(data?.guilds)) {
                for (const g of data.guilds) {
                    if (Array.isArray(g?.channels)) {
                        for (const ch of g.channels) recordChannel(ch, g.id);
                    }
                }
            }
        },
        GUILD_CREATE(g: { id?: string; channels?: Record<string, any>[] }) {
            if (Array.isArray(g?.channels)) {
                for (const ch of g.channels) recordChannel(ch, g.id);
            }
        },
        CHANNEL_CREATE(ch: Record<string, any>) {
            recordChannel(ch);
        },
    },

    gatewayBefore: {
        MESSAGE_CREATE(data: Record<string, any>) {
            if (!data || typeof data.id !== "string" || typeof data.channel_id !== "string") return;

            let mutated = false;
            // Prevent nonce-collision replacement bypass from other users.
            if (data.nonce && data.author?.id && data.author.id !== selfId) {
                const nonceKey = `${data.channel_id}:${String(data.nonce)}`;
                const prevId = nonces.get(nonceKey);
                if (prevId && prevId !== data.id) {
                    delete data.nonce;
                    mutated = true;
                } else {
                    if (nonces.size >= MAX_CACHE) {
                        const first = nonces.keys().next().value;
                        if (first !== undefined) nonces.delete(first);
                    }
                    nonces.set(nonceKey, data.id);
                }
            }

            putCached({
                id: data.id,
                channelId: data.channel_id,
                guildId: typeof data.guild_id === "string" ? data.guild_id : undefined,
                authorId: typeof data.author?.id === "string" ? data.author.id : undefined,
                authorBot: Boolean(data.author?.bot),
                flags: Number(data.flags) || 0,
                content: typeof data.content === "string" ? data.content : "",
                history: [],
                attachments: Array.isArray(data.attachments) ? data.attachments.slice() : [],
            });

            if (mutated) return data;
        },

        MESSAGE_UPDATE(data: Record<string, any>) {
            if (!data || typeof data.id !== "string") return;
            const prev = cache.get(data.id);
            if (!prev) return;

            const ignore = shouldIgnore(prev, true);
            let mutated = false;

            if (!ignore && typeof data.content === "string" && data.content !== prev.content) {
                prev.history.push(prev.content);
                prev.content = data.content;
                if (settings.store.inlineEdits) {
                    const historyLines = prev.history.map(old => `-# ~~${old}~~ (edited)`);
                    data.content = `${historyLines.join("\n")}\n${prev.content}`;
                    mutated = true;
                }
            }

            if (!ignore && settings.store.logDeletedAttachments && Array.isArray(data.attachments) && prev.attachments.length > 0) {
                const currentIds = new Set(data.attachments.map((a: any) => a?.id));
                const missing = prev.attachments.filter(a => a && !currentIds.has(a.id));
                if (missing.length > 0) {
                    data.attachments = [...missing, ...data.attachments];
                    mutated = true;
                }
                prev.attachments = data.attachments.slice();
            }

            if (mutated) return data;
        },

        MESSAGE_DELETE(data: { id?: string; channel_id?: string; guild_id?: string }) {
            if (!data || typeof data.id !== "string" || typeof data.channel_id !== "string") return;
            const prev = cache.get(data.id) ?? {
                id: data.id,
                channelId: data.channel_id,
                guildId: data.guild_id,
                authorId: undefined,
                authorBot: false,
                flags: 0,
                content: "",
                history: [],
                attachments: [],
            };
            if (!shouldIgnore(prev, false)) {
                return false;
            }
            cache.delete(data.id);
        },

        MESSAGE_DELETE_BULK(data: { ids?: string[]; channel_id?: string; guild_id?: string }) {
            if (!data || !Array.isArray(data.ids) || typeof data.channel_id !== "string") return;
            const remaining: string[] = [];
            let kept = 0;
            for (const id of data.ids) {
                const prev = cache.get(id) ?? {
                    id,
                    channelId: data.channel_id,
                    guildId: data.guild_id,
                    authorId: undefined,
                    authorBot: false,
                    flags: 0,
                    content: "",
                    history: [],
                    attachments: [],
                };
                if (!shouldIgnore(prev, false)) {
                    kept++;
                } else {
                    remaining.push(id);
                    cache.delete(id);
                }
            }
            if (kept === 0) return;
            if (remaining.length === 0) return false;
            data.ids = remaining;
            return data;
        },
    },
});
