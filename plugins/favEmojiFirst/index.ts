const { OptionType, definePlugin, definePluginSettings, dataStore, ui, stores, messages, native } = equicord;

const ALIAS_KEY = "FavoriteEmojiFirst_aliases";
let aliasMap: Record<string, string> = {};

const settings = definePluginSettings({
    aliases: {
        type: OptionType.COMPONENT,
        description: "Manage your emoji aliases.",
        render(): Equicord.UiNode {
            const count = Object.keys(aliasMap).length;
            return {
                type: "text",
                text: count > 0
                    ? `${count} emoji alias(es) configured. Use /emojialias <alias> <emoji> to add or edit.`
                    : "No emoji aliases yet. Use /emojialias <alias> <:name:id> to define one.",
                color: "muted",
            };
        },
    },
    clearAll: {
        type: OptionType.COMPONENT,
        description: "Delete all aliases.",
        render(): Equicord.UiNode {
            return {
                type: "button",
                id: "clear-aliases",
                label: "Clear All Aliases",
                variant: "danger",
                action: "clear",
            };
        },
        onAction(action: string) {
            if (action === "clear") {
                aliasMap = {};
                void dataStore.set(ALIAS_KEY, {});
                native.showToast?.("FavoriteEmojiFirst: cleared all emoji aliases");
            }
        },
    },
});

let removeMenu: (() => void) | null = null;

definePlugin({
    name: "FavoriteEmojiFirst",
    description: "Puts your favorite emoji first in the emoji autocomplete and also has emoji alias.",
    tags: ["Emotes", "Customisation"],
    authors: [
        { name: "Syncxv", id: "549244932213309442" },
        { name: "V", id: "343383572805058560" },
        { name: "justjxke", id: "852558183087472640" },
    ],
    settings,

    async start() {
        const saved = await dataStore.get<Record<string, string>>(ALIAS_KEY);
        if (saved && typeof saved === "object") aliasMap = { ...saved };
        removeMenu = ui.contextMenus.add("expression-picker", {
            icon: "icons/Star.svg",
            id: "vc-emoji-alias",
            label: "Set Emoji Alias",
            onClick(event) {
                const msg = event.channelId && event.messageId ? stores.message(event.channelId, event.messageId) : undefined;
                const source = event.value ?? msg?.content ?? "";
                const match = String(source).trim().match(/^<a?:([a-zA-Z0-9_]+):\d{17,20}>$/);
                if (match) {
                    const alias = match[1].toLowerCase();
                    aliasMap[alias] = match[0];
                    void dataStore.set(ALIAS_KEY, aliasMap);
                    native.showToast?.(`FavoriteEmojiFirst: set alias :${alias}: -> ${match[0]}`, "success");
                    return;
                }
                const entries = Object.entries(aliasMap);
                if (entries.length) {
                    const lines = entries.map(([a, e]) => `:${a}: -> ${e}`).join("\n");
                    native.copyToClipboard?.(lines);
                    ui.modals.alert(
                        `FavoriteEmojiFirst — ${entries.length} Alias(es)`,
                        `${lines}\n\nCopied list to clipboard. Select a custom emoji or use /emojialias <alias> <emoji> to add more.`,
                    );
                } else {
                    ui.modals.alert(
                        "FavoriteEmojiFirst — Emoji Aliases",
                        "No emoji aliases configured yet.\nSelect a custom emoji (<:name:id>), or run /emojialias <alias> <emoji>.",
                    );
                }
            },
        });
    },

    stop() {
        removeMenu?.();
        removeMenu = null;
    },

    onBeforeMessageSend(_channelId, message) {
        if (!message.content || Object.keys(aliasMap).length === 0) return;
        const next = message.content.replace(/<a?:[a-zA-Z0-9_]+:\d+>|:([a-zA-Z0-9_+-]+):/g, (full, name?: string) => {
            const replacement = name && Object.hasOwn(aliasMap, name.toLowerCase()) ? aliasMap[name.toLowerCase()] : undefined;
            return replacement ?? full;
        });
        if (next !== message.content) message.content = next;
    },

    commands: [
        {
            name: "emojialias",
            description: "Define or remove a custom :alias: -> emoji shortcut",
            usage: "/emojialias <alias> <emoji|delete>",
            execute(ctx) {
                const alias = (ctx.args[0] || "").replace(/^:|:$/g, "").toLowerCase();
                const target = ctx.args.slice(1).join(" ").trim();
                if (!/^[a-z0-9_+-]+$/.test(alias) || !target) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /emojialias <alias> <emoji|delete>");
                    return { cancel: true };
                }
                if (target.toLowerCase() === "delete") {
                    delete aliasMap[alias];
                    void dataStore.set(ALIAS_KEY, aliasMap);
                    messages.sendBotMessage(ctx.channelId, `Removed emoji alias :${alias}:.`);
                    return { cancel: true };
                }
                aliasMap[alias] = target;
                void dataStore.set(ALIAS_KEY, aliasMap);
                messages.sendBotMessage(ctx.channelId, `Set emoji alias :${alias}: -> ${target}`);
                return { cancel: true };
            },
        },
    ],
});
