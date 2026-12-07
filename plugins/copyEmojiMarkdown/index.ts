const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, native } = equicord;

const settings = definePluginSettings({
    copyUnicode: {
        type: OptionType.BOOLEAN,
        description: "Copy the raw unicode character instead of :name: for default emojis (👽)",
        default: true,
    },
});

function formatEmojiMarkdown(name: string, id?: string, animated?: boolean): string {
    const cleanName = name.replace(/~\d+$/, "");
    if (!id) {
        return settings.store.copyUnicode ? cleanName : `:${cleanName}:`;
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

const CUSTOM_EMOJI = /^<(a?):([^:]+):(\d+)>$/;
const cleanups: (() => void)[] = [];

function copySelectedEmoji(event: Equicord.UiClickEvent) {
    const message = event.channelId && event.messageId
        ? stores.message(event.channelId, event.messageId)
        : undefined;
    const selected = event.value?.trim() || String(message?.content ?? "").trim();
    const markup = CUSTOM_EMOJI.exec(selected);
    const emoji = event.value && !markup ? findGuildEmoji(selected) : null;
    const formatted = markup
        ? formatEmojiMarkdown(markup[2], markup[3], markup[1] === "a")
        : emoji
            ? formatEmojiMarkdown(emoji.name, emoji.id, emoji.animated)
            : undefined;
    if (!formatted) {
        native.showToast?.("Select a custom emoji or a message containing only that emoji.", "info");
        return;
    }
    if (native.copyToClipboard?.(formatted)) native.showToast?.(`Copied ${formatted}`, "success");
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
            usage: "/copyemoji <name|id>",
            execute(ctx) {
                const raw = ctx.rawArgs.trim();
                if (!raw) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /copyemoji <name|id>");
                    return { cancel: true };
                }
                const found = findGuildEmoji(raw);
                const formatted = found
                    ? formatEmojiMarkdown(found.name, found.id, found.animated)
                    : formatEmojiMarkdown(raw.replace(/^:|:$/g, ""));
                native.copyToClipboard?.(formatted);
                messages.sendBotMessage(ctx.channelId, `Copied emoji markdown: ${formatted}`);
                return { cancel: true };
            },
        },
    ],
});
