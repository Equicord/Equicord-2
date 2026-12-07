const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, native } = equicord;

const settings = definePluginSettings({
    copyUnicode: {
        type: OptionType.BOOLEAN,
        description: "Copy the raw unicode character instead of :name: for default emojis (👽)",
        default: true,
    },
});

const CUSTOM_EMOJI_RE = /<(a?):([^:]+):(\d+)>/g;
const CDN_EMOJI_RE = /https?:\/\/cdn\.discordapp\.com\/emojis\/(\d+)\.(png|webp|gif)(?:\?([^\s]+))?/i;

function formatEmojiMarkdown(name: string, id?: string, animated?: boolean): string {
    const cleanName = name.replace(/~\d+$/, "");
    if (!id) {
        const isAsciiShortcode = /^[a-z0-9_+-]+$/i.test(cleanName);
        if (settings.store.copyUnicode && !isAsciiShortcode) {
            return cleanName;
        }
        return `:${cleanName}:`;
    }
    return `<${animated ? "a" : ""}:${cleanName}:${id}>`;
}

function findGuildEmoji(query: string): { name: string; id: string; animated: boolean; } | null {
    const needle = query.replace(/^:|:$/g, "").toLowerCase();
    for (const guild of stores.guilds()) {
        const emojis: any[] = Array.isArray(guild?.emojis) ? guild.emojis : [];
        for (const e of emojis) {
            if (!e?.id || !e?.name) continue;
            if (String(e.name).toLowerCase() === needle || String(e.id) === needle) {
                return { name: String(e.name), id: String(e.id), animated: Boolean(e.animated) };
            }
        }
    }
    return null;
}

function extractEmojiMarkdown(input: string): string | undefined {
    const trimmed = input.trim();
    if (!trimmed) return undefined;

    const customMatches = [...trimmed.matchAll(CUSTOM_EMOJI_RE)];
    if (customMatches.length > 0) {
        return customMatches
            .map(m => formatEmojiMarkdown(m[2], m[3], m[1] === "a"))
            .join(" ");
    }

    const cdnMatch = CDN_EMOJI_RE.exec(trimmed);
    if (cdnMatch) {
        const id = cdnMatch[1];
        const ext = cdnMatch[2].toLowerCase();
        const query = cdnMatch[3] ?? "";
        const params = new URLSearchParams(query);
        const animated = ext === "gif" || params.get("animated") === "true";
        const guildEmoji = findGuildEmoji(id);
        return formatEmojiMarkdown(guildEmoji?.name ?? "emoji", id, animated || Boolean(guildEmoji?.animated));
    }

    const guildEmoji = findGuildEmoji(trimmed);
    if (guildEmoji) {
        return formatEmojiMarkdown(guildEmoji.name, guildEmoji.id, guildEmoji.animated);
    }

    return undefined;
}

const cleanups: (() => void)[] = [];

function copySelectedEmoji(event: Equicord.UiClickEvent) {
    const message = event.channelId && event.messageId
        ? stores.message(event.channelId, event.messageId)
        : undefined;
    const raw = event.value?.trim() || String(message?.content ?? "").trim();
    const formatted = extractEmojiMarkdown(raw);
    if (!formatted) {
        native.showToast?.("Select a custom emoji or a message containing one.", "info");
        return;
    }
    if (native.copyToClipboard?.(formatted)) {
        native.showToast?.("Success! Copied emoji markdown.", "success");
    }
}

definePlugin({
    name: "CopyEmojiMarkdown",
    description: "Allows you to copy emojis as formatted string (<:blobcatcozy:1026533070955872337>)",
    tags: ["Emotes", "Utility"],
    authors: [
        { name: "Happy enderman", id: "1083437693347827764" },
        { name: "Vishnya", id: "282541644484575233" },
    ],
    settings,

    start() {
        for (const nav of ["expression-picker", "message"]) {
            cleanups.push(ui.contextMenus.add(nav, {
                icon: "icons/Copy.svg",
                id: "vc-copy-emoji-markdown",
                label: "Copy Emoji Markdown",
                onClick: copySelectedEmoji,
            }));
        }
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },

    commands: [
        {
            name: "copyemoji",
            description: "Copy a custom or unicode emoji as formatted Discord markdown",
            usage: "/copyemoji <name|id|emoji>",
            execute(ctx) {
                const raw = ctx.rawArgs.trim();
                if (!raw) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /copyemoji <name|id|emoji>");
                    return { cancel: true };
                }
                const formatted = extractEmojiMarkdown(raw) ?? formatEmojiMarkdown(raw.replace(/^:|:$/g, ""));
                native.copyToClipboard?.(formatted);
                messages.sendBotMessage(ctx.channelId, `Copied emoji markdown: ${formatted}`);
                return { cancel: true };
            },
        },
    ],
});
