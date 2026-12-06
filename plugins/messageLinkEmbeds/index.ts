const { OptionType, definePlugin, definePluginSettings, RestAPI, native } = equicord;

const MESSAGE_LINK_RE = /https?:\/\/(?:(?:ptb|canary)\.)?discord(?:app)?\.com\/channels\/(\d+|@me)\/(\d+)\/(\d+)/g;

interface CachedLinkedMsg {
    authorName: string;
    authorAvatar?: string;
    content: string;
    timestamp?: string;
    imageUrl?: string;
    guildId: string;
    channelId: string;
    messageId: string;
    authorId?: string;
}

const messageCache = new Map<string, CachedLinkedMsg>();
const inFlight = new Set<string>();

function parseIdList(): Set<string> {
    const out = new Set<string>();
    for (const part of settings.store.idList.split(",")) {
        const s = part.trim();
        if (s) out.add(s);
    }
    return out;
}

function isAllowed(guildId: string, channelId: string, authorId?: string): boolean {
    const ids = parseIdList();
    const matched = ids.has(guildId) || ids.has(channelId) || (authorId ? ids.has(authorId) : false);
    return settings.store.listMode === "whitelist" ? matched : !matched;
}

function prefetchLinkedMessage(guildId: string, channelId: string, messageId: string): void {
    const key = `${channelId}:${messageId}`;
    if (messageCache.has(key) || inFlight.has(key)) return;
    inFlight.add(key);
    RestAPI.get<any>({ url: `/channels/${channelId}/messages?limit=1&around=${messageId}` })
        .then(res => {
            const list = Array.isArray(res.body) ? res.body : [];
            const found = list.find((m: any) => m?.id === messageId) ?? list[0];
            if (!found) return;
            const author = found.author ?? {};
            const firstImg = Array.isArray(found.attachments)
                ? found.attachments.find((a: any) => a?.content_type?.startsWith?.("image/") || /\.(png|jpe?g|gif|webp)$/i.test(a?.filename ?? ""))
                : null;
            if (messageCache.size >= 300) {
                const oldest = messageCache.keys().next().value;
                if (oldest !== undefined) messageCache.delete(oldest);
            }
            messageCache.set(key, {
                authorName: author.global_name || author.username || "Unknown User",
                authorAvatar: author.id && author.avatar ? `https://cdn.discordapp.com/avatars/${author.id}/${author.avatar}.png` : undefined,
                content: typeof found.content === "string" ? found.content : "",
                timestamp: found.timestamp,
                imageUrl: firstImg?.url,
                guildId,
                channelId,
                messageId,
                authorId: author.id,
            });
        })
        .catch(() => {})
        .finally(() => inFlight.delete(key));
}

const settings = definePluginSettings({
    messageBackgroundColor: {
        description: "Background color for messages in rich embeds",
        type: OptionType.BOOLEAN,
        default: false,
    },
    automodEmbeds: {
        description: "Use automod embeds instead of rich embeds (smaller but less info)",
        type: OptionType.SELECT,
        options: [
            { label: "Always use automod embeds", value: "always" },
            { label: "Prefer automod embeds, but use rich embeds if some content can't be shown", value: "prefer" },
            { label: "Never use automod embeds", value: "never", default: true },
        ],
    },
    listMode: {
        description: "Whether to use ID list as blacklist or whitelist",
        type: OptionType.SELECT,
        options: [
            { label: "Blacklist", value: "blacklist", default: true },
            { label: "Whitelist", value: "whitelist" },
        ],
    },
    idList: {
        description: "Guild/channel/user IDs to blacklist or whitelist (separate with comma)",
        type: OptionType.STRING,
        default: "",
    },
    clearMessageCache: {
        type: OptionType.COMPONENT,
        description: "Clear the linked message cache",
        render: (): Equicord.UiNode => ({
            type: "row",
            gap: 8,
            children: [
                {
                    type: "button",
                    id: "mle-clear",
                    label: `Clear the linked message cache (${messageCache.size})`,
                    variant: "secondary",
                    size: "small",
                    action: "clear",
                },
            ],
        }),
        onAction: action => {
            if (action === "clear") {
                messageCache.clear();
                native.showToast?.("Cleared linked message cache.");
            }
        },
    },
});

definePlugin({
    name: "MessageLinkEmbeds",
    description: "Adds a preview to messages that link another message",
    authors: [
        { name: "sunnie", id: "406028027768733696" },
        { name: "V", id: "343383572805058560" },
        { name: "RyanCaoDev", id: "952235800110694471" },
    ],
    tags: ["Chat", "Appearance"],
    settings,

    stop() {
        messageCache.clear();
        inFlight.clear();
    },

    gatewayBefore: {
        MESSAGE_CREATE(msg: Record<string, any>) {
            // Cache every message we see live so links to recent messages embed instantaneously!
            if (typeof msg?.channel_id === "string" && typeof msg?.id === "string" && msg?.author) {
                const key = `${msg.channel_id}:${msg.id}`;
                messageCache.set(key, {
                    authorName: msg.author.global_name || msg.author.username || "Unknown User",
                    content: typeof msg.content === "string" ? msg.content : "",
                    timestamp: msg.timestamp,
                    guildId: typeof msg.guild_id === "string" ? msg.guild_id : "@me",
                    channelId: msg.channel_id,
                    messageId: msg.id,
                    authorId: msg.author.id,
                });
            }

            if (typeof msg?.content !== "string" || !msg.content.includes("/channels/")) return;
            let changed = false;
            MESSAGE_LINK_RE.lastIndex = 0;
            let m: RegExpExecArray | null;
            while ((m = MESSAGE_LINK_RE.exec(msg.content)) !== null) {
                const [, guildId, channelId, messageId] = m;
                if (!isAllowed(guildId, channelId)) continue;
                const cached = messageCache.get(`${channelId}:${messageId}`);
                if (!cached) {
                    prefetchLinkedMessage(guildId, channelId, messageId);
                    continue;
                }
                if (!isAllowed(guildId, channelId, cached.authorId)) continue;
                if (!Array.isArray(msg.embeds)) msg.embeds = [];
                const embed: Record<string, unknown> = {
                    type: "rich",
                    author: {
                        name: cached.authorName,
                        ...(cached.authorAvatar ? { icon_url: cached.authorAvatar } : {}),
                    },
                    description: cached.content || "(no text content)",
                    url: m[0],
                    ...(cached.timestamp ? { timestamp: cached.timestamp } : {}),
                    ...(cached.imageUrl ? { image: { url: cached.imageUrl } } : {}),
                    footer: { text: `Jump to message #${messageId}` },
                };
                msg.embeds.push(embed);
                changed = true;
            }
            if (changed) return msg;
        },
    },
});
