const { OptionType, definePlugin, definePluginSettings, dataStore, ui, stores, messages, native } = equicord;

const ALIAS_KEY = "FavoriteEmojiFirst_aliases";
const UPSTREAM_ALIAS_KEY = "emoji-aliases";
const ALIAS_NAME_RE = /^[a-z0-9_]{2,32}$/;

let aliasMap: Record<string, string> = {};
let draftAlias = "";
let draftEmoji = "";
const cleanups: (() => void)[] = [];

function normalizeAlias(input: string): string {
    return input.trim().replace(/^:+|:+$/g, "").toLowerCase();
}

function validateAlias(input: string): string | null {
    const normalized = normalizeAlias(input);
    if (!normalized) return "Alias is required.";
    if (!ALIAS_NAME_RE.test(normalized)) {
        return "Alias must be 2-32 characters and only use lowercase letters, numbers, or underscores.";
    }
    return null;
}

function persistAliases(): void {
    void dataStore.set(ALIAS_KEY, aliasMap);
}

function expandAliases(content: string): string {
    if (!content || Object.keys(aliasMap).length === 0) return content;
    return content.replace(/<a?:[a-zA-Z0-9_]+:\d+>|:([a-z0-9_]{2,32}):/gi, (full, name?: string) => {
        if (!name) return full;
        const key = name.toLowerCase();
        return Object.hasOwn(aliasMap, key) ? aliasMap[key] : full;
    });
}

function handleSetAliasClick(event: Equicord.UiClickEvent): void {
    const msg = event.channelId && event.messageId ? stores.message(event.channelId, event.messageId) : undefined;
    const source = event.value ?? msg?.content ?? "";
    const match = String(source).trim().match(/<(a?):([a-zA-Z0-9_]+):(\d{17,20})>/);
    if (match) {
        const candidate = normalizeAlias(match[2]);
        const validAlias = ALIAS_NAME_RE.test(candidate) ? candidate : `emoji_${match[3].slice(-4)}`;
        const existingAlias = Object.entries(aliasMap).find(([, val]) => val === match[0])?.[0];
        if (existingAlias) {
            ui.modals.confirm({
                title: "Edit Emoji Alias",
                body: `Current alias for ${match[0]} is :${existingAlias}:.\nUse /emojialias <newAlias> ${match[0]} to rename, or confirm to remove.`,
                confirmText: "Remove Alias",
                onConfirm() {
                    delete aliasMap[existingAlias];
                    persistAliases();
                    native.showToast?.(`Removed alias :${existingAlias}:`, "success");
                },
            });
            return;
        }
        aliasMap[validAlias] = match[0];
        persistAliases();
        native.showToast?.(`Alias set: :${validAlias}: -> ${match[0]}`, "success");
        return;
    }

    const entries = Object.entries(aliasMap).sort(([a], [b]) => a.localeCompare(b));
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
            "No aliases set yet.\nSelect a custom emoji (<:name:id>), or run /emojialias <alias> <emoji>.",
        );
    }
}

const settings = definePluginSettings({
    aliases: {
        type: OptionType.COMPONENT,
        description: "Manage your emoji aliases.",
        render(): Equicord.UiNode {
            const entries = Object.entries(aliasMap).sort(([a], [b]) => a.localeCompare(b));
            const rows: Equicord.UiNode[] = entries.length > 0
                ? entries.map(([alias, target]) => ({
                    type: "row",
                    gap: 8,
                    justify: "between",
                    children: [
                        { type: "text", text: `:${alias}: → ${target}`, size: 13 },
                        {
                            type: "button",
                            id: `remove-alias-${alias}`,
                            label: "Remove",
                            icon: "icons/Trash.svg",
                            variant: "danger_secondary",
                            size: "small",
                            action: `remove:${alias}`,
                        },
                    ],
                }))
                : [{ type: "text", text: "No aliases set yet.", color: "muted", size: 13 }];

            return {
                type: "stack",
                gap: 8,
                children: [
                    ...rows,
                    { type: "divider" },
                    {
                        type: "row",
                        gap: 6,
                        children: [
                            {
                                type: "input",
                                id: "fav-alias-name",
                                value: draftAlias,
                                placeholder: "alias (2-32 chars)",
                                action: "draftAlias",
                            },
                            {
                                type: "input",
                                id: "fav-alias-emoji",
                                value: draftEmoji,
                                placeholder: "<:name:id> or unicode emoji",
                                action: "draftEmoji",
                            },
                            {
                                type: "button",
                                id: "fav-alias-add",
                                label: "Add",
                                icon: "icons/PlusSmall.svg",
                                variant: "primary",
                                size: "small",
                                action: "add",
                            },
                        ],
                    },
                ],
            };
        },
        onAction(action: string, value?: string) {
            if (action === "draftAlias") {
                draftAlias = value ?? "";
                return;
            }
            if (action === "draftEmoji") {
                draftEmoji = value ?? "";
                return;
            }
            if (action === "add") {
                const err = validateAlias(draftAlias);
                if (err) {
                    native.showToast?.(err, "warning");
                    return;
                }
                const target = draftEmoji.trim();
                if (!target) {
                    native.showToast?.("Enter an emoji or <:name:id> target.", "warning");
                    return;
                }
                const key = normalizeAlias(draftAlias);
                if (Object.hasOwn(aliasMap, key) && aliasMap[key] !== target) {
                    native.showToast?.(`Duplicate alias :${key}: already exists.`, "warning");
                    return;
                }
                aliasMap[key] = target;
                draftAlias = "";
                draftEmoji = "";
                persistAliases();
                native.showToast?.(`Alias set: :${key}: -> ${target}`, "success");
                return;
            }
            if (action.startsWith("remove:")) {
                const key = action.slice(7);
                if (Object.hasOwn(aliasMap, key)) {
                    delete aliasMap[key];
                    persistAliases();
                    native.showToast?.(`Removed alias :${key}:`, "success");
                }
            }
        },
    },
    clearAll: {
        type: OptionType.COMPONENT,
        description: "Delete all aliases.",
        render(): Equicord.UiNode {
            return {
                type: "button",
                id: "clear-aliases",
                label: "Delete all aliases",
                icon: "icons/Trash.svg",
                variant: "danger",
                size: "small",
                disabled: Object.keys(aliasMap).length === 0,
                action: "clear",
            };
        },
        onAction(action: string) {
            if (action === "clear" && Object.keys(aliasMap).length > 0) {
                ui.modals.confirm({
                    title: "Delete all aliases",
                    body: `Are you sure you want to delete all ${Object.keys(aliasMap).length} emoji alias(es)? This cannot be undone.`,
                    confirmText: "Delete all aliases",
                    onConfirm() {
                        aliasMap = {};
                        persistAliases();
                        native.showToast?.("Deleted all emoji aliases.", "success");
                    },
                });
            }
        },
    },
});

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
        if (saved && typeof saved === "object") {
            aliasMap = { ...saved };
        } else {
            const legacy = await dataStore.get<Record<string, any>>(UPSTREAM_ALIAS_KEY);
            if (legacy && typeof legacy === "object") {
                for (const [k, v] of Object.entries(legacy)) {
                    if (!ALIAS_NAME_RE.test(k)) continue;
                    if (typeof v === "string") {
                        aliasMap[k] = v;
                    } else if (v && typeof v === "object") {
                        if (v.kind === "custom" && v.id && v.name) {
                            aliasMap[k] = `<${v.animated ? "a" : ""}:${v.name}:${v.id}>`;
                        } else if (v.kind === "unicode" && (v.surrogates || v.name)) {
                            aliasMap[k] = String(v.surrogates || v.name);
                        }
                    }
                }
            }
        }

        const menuItem = {
            icon: "icons/Star.svg",
            id: "vc-emoji-alias-set",
            label: "Set alias",
            onClick: handleSetAliasClick,
        };
        cleanups.push(
            ui.contextMenus.add("expression-picker", menuItem),
            ui.contextMenus.add("message", menuItem),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
        draftAlias = "";
        draftEmoji = "";
    },

    onBeforeMessageSend(_channelId, message) {
        if (!message.content) return;
        const next = expandAliases(message.content);
        if (next !== message.content) message.content = next;
    },

    onBeforeMessageEdit(_channelId, _messageId, message) {
        if (!message.content) return;
        const next = expandAliases(message.content);
        if (next !== message.content) message.content = next;
    },

    commands: [
        {
            name: "emojialias",
            description: "Define or remove a custom :alias: -> emoji shortcut",
            usage: "/emojialias <alias> <emoji|delete>",
            execute(ctx) {
                const rawAlias = ctx.args[0] || "";
                const target = ctx.args.slice(1).join(" ").trim();
                const alias = normalizeAlias(rawAlias);
                const err = validateAlias(alias);
                if (err || !target) {
                    messages.sendBotMessage(ctx.channelId, err && rawAlias ? err : "Usage: /emojialias <alias> <emoji|delete>");
                    return { cancel: true };
                }
                if (target.toLowerCase() === "delete") {
                    if (!Object.hasOwn(aliasMap, alias)) {
                        messages.sendBotMessage(ctx.channelId, `Alias :${alias}: does not exist.`);
                        return { cancel: true };
                    }
                    delete aliasMap[alias];
                    persistAliases();
                    messages.sendBotMessage(ctx.channelId, `Removed emoji alias :${alias}:.`);
                    return { cancel: true };
                }
                aliasMap[alias] = target;
                persistAliases();
                messages.sendBotMessage(ctx.channelId, `Set emoji alias :${alias}: -> ${target}`);
                return { cancel: true };
            },
        },
    ],
});
