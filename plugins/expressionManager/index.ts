const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, native, RestAPI } = equicord;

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

interface FoundExpression {
    kind: "emojis" | "stickers";
    id: string;
    name: string;
    url: string;
    guildId?: string;
}

const CUSTOM_EMOJI_RE = /<(a?):([a-zA-Z0-9_]+):(\d{17,20})>/g;

function collectExpressions(event: Equicord.UiClickEvent): FoundExpression[] {
    const results: FoundExpression[] = [];
    const guildId = event.guildId || (event.channelId ? stores.channel(event.channelId)?.guild_id : undefined);
    const msg = event.channelId && event.messageId ? stores.message(event.channelId, event.messageId) : undefined;

    if (msg) {
        if (Array.isArray(msg.sticker_items)) {
            for (const s of msg.sticker_items) {
                if (!s?.id) continue;
                results.push({
                    kind: "stickers",
                    id: String(s.id),
                    name: String(s.name || s.id),
                    url: `https://media.discordapp.net/stickers/${s.id}.png`,
                    guildId,
                });
            }
        }
        if (typeof msg.content === "string") {
            for (const m of msg.content.matchAll(CUSTOM_EMOJI_RE)) {
                const animated = m[1] === "a";
                const name = m[2];
                const id = m[3];
                results.push({
                    kind: "emojis",
                    id,
                    name,
                    url: `https://cdn.discordapp.com/emojis/${id}.${animated ? "gif" : "png"}`,
                    guildId,
                });
            }
        }
    }

    if (event.value && guildId && /^\d+$/.test(event.value)) {
        const guild = stores.guild(guildId);
        const sticker = guild?.stickers?.find((item: any) => item?.id === event.value);
        if (sticker) {
            const format = ({ 1: "png", 2: "png", 3: "json", 4: "gif" } as const)[sticker.format_type as 1 | 2 | 3 | 4] ?? "png";
            results.push({ kind: "stickers", id: sticker.id, name: sticker.name, url: `https://media.discordapp.net/stickers/${sticker.id}.${format}`, guildId });
        }
        const emoji = guild?.emojis?.find((item: any) => item?.id === event.value);
        if (emoji) {
            results.push({ kind: "emojis", id: emoji.id, name: emoji.name, url: `https://cdn.discordapp.com/emojis/${emoji.id}.${emoji.animated ? "gif" : "png"}`, guildId });
        }
    }

    return results;
}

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
        cleanups.push(
            ui.contextMenus.add("expression-picker", {
                icon: "icons/ReactionPlus.svg",
                id: "vc-clone-expression",
                label: "Clone Emoji / Sticker",
                onClick(event) {
                    const items = collectExpressions(event);
                    if (!items.length) {
                        native.showToast?.("ExpressionManager: no emoji or sticker found in context", "warning");
                        return;
                    }
                    const urls = items.map(i => i.url);
                    native.copyToClipboard?.(urls.join("\n"));
                    const preview = items.slice(0, 8).map(i => `• ${i.name} (${i.kind === "emojis" ? "emoji" : "sticker"}): ${i.url}`).join("\n");
                    ui.modals.alert(
                        "ExpressionManager — Cloned URLs Copied",
                        `Copied ${items.length} expression CDN URL(s) to clipboard:\n\n${preview}`,
                    );
                },
            }),
        );
        if (settings.store.stickerCopyAndOpen) {
            cleanups.push(
                ui.contextMenus.add("expression-picker", {
                    icon: "icons/Link.svg",
                    id: "vc-copy-sticker-link",
                    label: "Copy Sticker Link",
                    onClick(event) {
                        const stickers = collectExpressions(event).filter(i => i.kind === "stickers");
                        if (!stickers.length) {
                            native.showToast?.("ExpressionManager: no sticker found in context (use /stickerurl <name>)", "warning");
                            return;
                        }
                        native.copyToClipboard?.(stickers.map(s => s.url).join("\n"));
                        native.showToast?.(
                            stickers.length === 1
                                ? `Copied sticker link (${stickers[0].name})`
                                : `Copied ${stickers.length} sticker links`,
                            "success",
                        );
                    },
                }),
            );
        }
        if (settings.store.editAndDelete) {
            cleanups.push(
                ui.contextMenus.add("expression-picker", {
                    icon: "icons/Trash.svg",
                    id: "vc-delete-expression",
                    label: "Delete Expression",
                    danger: true,
                    onClick(event) {
                        const guildId = event.guildId || (event.channelId ? stores.channel(event.channelId)?.guild_id : undefined);
                        if (!guildId) {
                            native.showToast?.("ExpressionManager: open a server expression to delete it", "warning");
                            return;
                        }
                        const items = collectExpressions(event);
                        const target = items.find(item => item.id === event.value && item.guildId === guildId);
                        if (!target) {
                            native.showToast?.("ExpressionManager: no server emoji or sticker found to delete", "warning");
                            return;
                        }
                        const kindLabel = target.kind === "emojis" ? "emoji" : "sticker";
                        ui.modals.confirm({
                            title: "Delete Server Expression",
                            body: `Permanently delete ${kindLabel} "${target.name}" (${target.id}) from server ${guildId}?`,
                            confirmText: "Delete",
                            onConfirm() {
                                void RestAPI.del(`/guilds/${guildId}/${target.kind}/${target.id}`)
                                    .then(() => {
                                        native.showToast?.(`ExpressionManager: deleted ${kindLabel} "${target.name}"`, "success");
                                    })
                                    .catch(() => {
                                        native.showToast?.(`ExpressionManager: failed to delete ${kindLabel} "${target.name}"`, "danger");
                                    });
                            },
                        });
                    },
                }),
            );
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
