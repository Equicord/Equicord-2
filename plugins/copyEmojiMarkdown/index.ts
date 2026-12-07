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

let removeMenu: (() => void) | null = null;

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
        removeMenu = ui.contextMenus.add("expression-picker", {
            id: "vc-copy-emoji-markdown",
            label: "Copy Emoji Markdown",
            onClick(event) {
                const guildId = event.guildId || stores.guilds()[0]?.id;
                const guild = guildId ? stores.guild(guildId) : undefined;
                const emojis: any[] = Array.isArray(guild?.emojis) ? guild.emojis : [];
                if (!emojis.length) {
                    native.showToast?.("CopyEmojiMarkdown: use /copyemoji <name> to copy emoji markdown", "info");
                    return;
                }
                const first = emojis[0];
                const formatted = formatEmojiMarkdown(String(first.name), String(first.id), Boolean(first.animated));
                native.copyToClipboard?.(formatted);
                native.showToast?.(`Copied ${formatted}`, "success");
            },
        });
    },

    stop() {
        removeMenu?.();
        removeMenu = null;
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
