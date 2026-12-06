const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, native } = equicord;

const settings = definePluginSettings({
    editAndDelete: {
        type: OptionType.BOOLEAN,
        description: 'Add "Edit" and "Delete" options to the expression picker context menu',
        default: true,
    },
    stickerCopyAndOpen: {
        type: OptionType.BOOLEAN,
        description: 'Add "Copy Sticker Link" and "Open Sticker Link" options to the sticker context menu',
        default: true,
    },
    recents: {
        type: OptionType.BOOLEAN,
        description: 'Add "Remove from Recents" option to the context menu of frequently used expressions',
        default: true,
    },
});

const cleanups: (() => void)[] = [];

definePlugin({
    name: "ExpressionManager",
    description: "Clone Emotes & Stickers. Adds context menu options to quickly clone, edit, or delete them. Also adds Copy & Save options for stickers",
    tags: ["Emotes", "Servers"],
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "Nuckyz", id: "235834946571337729" },
        { name: "Amelia", id: "1098234477626544180" },
        { name: "sadan", id: "521819891141967883" },
    ],
    settings,

    start() {
        cleanups.push(ui.contextMenus.add("expression-picker", { id: "vc-clone-expression", label: "Clone Emoji / Sticker" }));
        if (settings.store.stickerCopyAndOpen) {
            cleanups.push(ui.contextMenus.add("expression-picker", { id: "vc-copy-sticker-link", label: "Copy Sticker Link" }));
        }
        if (settings.store.editAndDelete) {
            cleanups.push(ui.contextMenus.add("expression-picker", { id: "vc-delete-expression", label: "Delete Expression", danger: true }));
        }
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },

    commands: [
        {
            name: "stickerurl",
            description: "Copy CDN URL for a sticker by name or ID across cached servers",
            usage: "/stickerurl <nameOrId>",
            execute(ctx) {
                const q = ctx.rawArgs.trim().toLowerCase();
                if (!q) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /stickerurl <nameOrId>");
                    return { cancel: true };
                }
                for (const g of stores.guilds()) {
                    const stickers: any[] = Array.isArray(g?.stickers) ? g.stickers : [];
                    const found = stickers.find(s => String(s?.id) === q || String(s?.name ?? "").toLowerCase() === q);
                    if (found?.id) {
                        const url = `https://media.discordapp.net/stickers/${found.id}.png`;
                        native.copyToClipboard?.(url);
                        messages.sendBotMessage(ctx.channelId, `Copied sticker URL (${found.name}): ${url}`);
                        return { cancel: true };
                    }
                }
                messages.sendBotMessage(ctx.channelId, `Sticker "${q}" not found in cached servers.`);
                return { cancel: true };
            },
        },
    ],
});
