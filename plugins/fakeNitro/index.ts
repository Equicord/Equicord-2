const { OptionType, definePlugin, definePluginSettings } = equicord;

const mediaSizes = [16, 32, 48, 56, 64, 96, 128, 160, 256, 512, 1024] as const;
const DEFAULT_EMOJI_SIZE = 48;
const DEFAULT_STICKER_SIZE = 160;

const CUSTOM_EMOJI_RE = /<(a?):([a-zA-Z0-9_]+):(\d+)>/g;

let hasNitro = false;
const guildEmojis = new Map<string, Set<string>>(); // guildId -> emojiIds
const channelToGuild = new Map<string, string>();
const stickerNames = new Map<string, { name: string; format_type?: number }>();

const settings = definePluginSettings({
    enableEmojiBypass: {
        description: "Allows sending fake emojis (also bypasses missing permission to use custom emojis)",
        type: OptionType.BOOLEAN,
        default: true,
        restartNeeded: true,
    },
    emojiSize: {
        description: "Size of the emojis when sending",
        type: OptionType.SELECT,
        options: mediaSizes.map(size => ({
            label: `${size}px`,
            value: size,
            default: size === DEFAULT_EMOJI_SIZE,
        })),
    },
    transformEmojis: {
        description: "Whether to transform fake emojis into real ones",
        type: OptionType.BOOLEAN,
        default: true,
        restartNeeded: true,
    },
    enableStickerBypass: {
        description: "Allows sending fake stickers (also bypasses missing permission to use stickers)",
        type: OptionType.BOOLEAN,
        default: true,
        restartNeeded: true,
    },
    stickerSize: {
        description: "Size of the stickers when sending",
        type: OptionType.SELECT,
        options: mediaSizes.map(size => ({
            label: `${size}px`,
            value: size,
            default: size === DEFAULT_STICKER_SIZE,
        })),
    },
    transformStickers: {
        description: "Whether to transform fake stickers into real ones",
        type: OptionType.BOOLEAN,
        default: true,
        restartNeeded: true,
    },
    transformCompoundSentence: {
        description: "Whether to transform fake stickers and emojis in compound sentences (sentences with more content than just the fake emoji or sticker link)",
        type: OptionType.BOOLEAN,
        default: false,
    },
    enableStreamQualityBypass: {
        description: "Allow streaming in nitro quality",
        type: OptionType.BOOLEAN,
        default: true,
        restartNeeded: true,
    },
    useStickerHyperLinks: {
        description: "Whether to use hyperlinks when sending fake stickers",
        type: OptionType.BOOLEAN,
        default: true,
    },
    useEmojiHyperLinks: {
        description: "Whether to use hyperlinks when sending fake emojis",
        type: OptionType.BOOLEAN,
        default: true,
    },
    hyperLinkText: {
        description: "What text the hyperlink should use. {{NAME}} will be replaced with the emoji/sticker name.",
        type: OptionType.STRING,
        default: "{{NAME}}",
    },
    disableEmbedPermissionCheck: {
        description: "Whether to disable the embed permission check when sending fake emojis and stickers",
        type: OptionType.BOOLEAN,
        default: false,
    },
});

function formatHyperlink(name: string, url: string, useHyperlink: boolean): string {
    if (!useHyperlink) return url;
    const label = (settings.store.hyperLinkText || "{{NAME}}").replace(/\{\{NAME\}\}/g, name);
    return `[${label}](${url})`;
}

function rewriteEmojis(channelId: string, content: string): string {
    if (!settings.store.enableEmojiBypass || hasNitro) return content;
    const guildId = channelToGuild.get(channelId);
    const localEmojis = guildId ? guildEmojis.get(guildId) : undefined;
    const size = Number(settings.store.emojiSize) || DEFAULT_EMOJI_SIZE;

    return content.replace(CUSTOM_EMOJI_RE, (full, animated: string, name: string, id: string) => {
        const isAnimated = animated === "a";
        if (!isAnimated && localEmojis?.has(id)) return full;
        const ext = isAnimated ? "gif" : "webp";
        const url = `https://cdn.discordapp.com/emojis/${id}.${ext}?size=${size}&name=${encodeURIComponent(name)}${isAnimated ? "&animated=true" : ""}`;
        return formatHyperlink(name, url, settings.store.useEmojiHyperLinks);
    });
}

function recordGuild(g: Record<string, any>): void {
    if (typeof g?.id !== "string") return;
    if (Array.isArray(g.channels)) {
        for (const ch of g.channels) {
            if (typeof ch?.id === "string") channelToGuild.set(ch.id, g.id);
        }
    }
    if (Array.isArray(g.emojis)) {
        const set = new Set<string>();
        for (const e of g.emojis) {
            if (typeof e?.id === "string") set.add(e.id);
        }
        guildEmojis.set(g.id, set);
    }
    if (Array.isArray(g.stickers)) {
        for (const s of g.stickers) {
            if (typeof s?.id === "string") {
                stickerNames.set(s.id, { name: String(s.name ?? "sticker"), format_type: Number(s.format_type) || 1 });
            }
        }
    }
}

definePlugin({
    name: "FakeNitro",
    description: "Allows you to send fake emojis/stickers, use nitro themes, and stream in nitro quality",
    authors: [
        { name: "ArjixWasTaken", id: "674710789138939916" },
        { name: "D3SOX", id: "201052085641281538" },
        { name: "V", id: "343383572805058560" },
        { name: "fawn", id: "336678828233588736" },
        { name: "Captain", id: "347366054806159360" },
        { name: "Nuckyz", id: "235834946571337729" },
        { name: "AutumnVN", id: "393694671383166998" },
        { name: "sadan", id: "521819891141967883" },
    ],
    tags: ["Emotes", "Appearance", "Customisation", "Chat"],
    settings,

    stop() {
        hasNitro = false;
        guildEmojis.clear();
        channelToGuild.clear();
        stickerNames.clear();
    },

    gateway: {
        READY(data: { user?: { premium_type?: number }; guilds?: Record<string, any>[] }) {
            hasNitro = Boolean(data?.user?.premium_type && data.user.premium_type > 0);
            if (Array.isArray(data?.guilds)) {
                for (const g of data.guilds) recordGuild(g);
            }
        },
        GUILD_CREATE(g: Record<string, any>) {
            recordGuild(g);
        },
    },

    gatewayBefore: {
        READY(data: Record<string, any>) {
            // Capture real Nitro status before any bypass overwrites it, and optionally unlock stream quality.
            hasNitro = Boolean(data?.user?.premium_type && data.user.premium_type > 0);
            if (settings.store.enableStreamQualityBypass && data?.user && !data.user.premium_type) {
                data.user.premium_type = 2;
                return data;
            }
        },
    },

    onBeforeMessageSend(channelId, message) {
        if (typeof message.content === "string" && message.content.includes("<")) {
            message.content = rewriteEmojis(channelId, message.content);
        }
    },

    onBeforeMessageEdit(channelId, _messageId, message) {
        if (typeof message.content === "string" && message.content.includes("<")) {
            message.content = rewriteEmojis(channelId, message.content);
        }
    },

    onBeforeRestRequest(req) {
        if (!settings.store.enableStickerBypass || hasNitro) return;
        if (req.method !== "POST" || !/^\/channels\/\d+\/messages$/.test(req.url)) return;
        const ids: unknown = req.body?.sticker_ids;
        if (!Array.isArray(ids) || ids.length === 0) return;
        const size = Number(settings.store.stickerSize) || DEFAULT_STICKER_SIZE;
        const links = ids.map(rawId => {
            const id = String(rawId);
            const info = stickerNames.get(id);
            const url = `https://media.discordapp.net/stickers/${id}.webp?size=${size}`;
            return formatHyperlink(info?.name ?? "sticker", url, settings.store.useStickerHyperLinks);
        });
        delete req.body.sticker_ids;
        const existing = typeof req.body.content === "string" ? req.body.content.trim() : "";
        req.body.content = existing ? `${existing}\n${links.join(" ")}` : links.join(" ");
    },
});
