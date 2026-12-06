const { OptionType, definePlugin, definePluginSettings, storage, files, native } = equicord;

const STORAGE_KEY = "whitelistedEmojis";
let draftEmoji = "";

function loadWhitelist(): string[] {
    const raw = storage.get<unknown>(STORAGE_KEY, []);
    return Array.isArray(raw) ? raw.filter((x): x is string => typeof x === "string" && x.length > 0) : [];
}

function saveWhitelist(list: string[]): void {
    storage.set(STORAGE_KEY, [...new Set(list)]);
}

const CUSTOM_EMOJI_RE = /<a?:([a-zA-Z0-9_]+):(\d+)>/g;
const UNICODE_EMOJI_RE = /\p{Extended_Pictographic}/gu;

const settings = definePluginSettings({
    defaultEmojis: {
        type: OptionType.BOOLEAN,
        description: "Hide default Unicode emojis from the autocomplete unless whitelisted.",
        default: true,
    },
    serverEmojis: {
        type: OptionType.BOOLEAN,
        description: "Hide custom server emojis from the autocomplete unless whitelisted.",
        default: true,
    },
    disableToasts: {
        type: OptionType.BOOLEAN,
        description: "Don't show toasts when adding or removing emojis.",
        default: false,
    },
    whiteListedEmojis: {
        type: OptionType.COMPONENT,
        description: "Whitelisted Emojis",
        render: (): Equicord.UiNode => {
            const list = loadWhitelist();
            return {
                type: "card",
                gap: 8,
                padding: 10,
                bordered: true,
                children: [
                    {
                        type: "row",
                        gap: 8,
                        children: [
                            { type: "input", id: "we-input", value: draftEmoji, placeholder: "Emoji name, ID, or Unicode emoji", action: "draft" },
                            { type: "button", id: "we-add", label: "Whitelist", variant: "primary", size: "small", action: "add" },
                        ],
                    },
                    ...(list.length === 0
                        ? [{ type: "text" as const, text: "No emojis whitelisted yet (plugin passes all emojis until at least one is whitelisted).", size: 12, color: "muted" as const }]
                        : list.map((e): Equicord.UiNode => ({
                              type: "row",
                              gap: 8,
                              children: [
                                  { type: "text", text: e, size: 13 },
                                  { type: "button", id: `we-del-${e}`, label: "Remove", variant: "danger_secondary", size: "small", action: `remove:${e}` },
                              ],
                          }))),
                ],
            };
        },
        onAction: (action, value) => {
            if (action === "draft") {
                draftEmoji = (value ?? "").trim();
            } else if (action === "add" && draftEmoji) {
                saveWhitelist([...loadWhitelist(), draftEmoji]);
                if (!settings.store.disableToasts) native.showToast?.(`Whitelisted emoji: ${draftEmoji}`);
                draftEmoji = "";
            } else if (action.startsWith("remove:")) {
                const target = action.slice("remove:".length);
                saveWhitelist(loadWhitelist().filter(e => e !== target));
                if (!settings.store.disableToasts) native.showToast?.(`Removed emoji: ${target}`);
            }
        },
    },
    exportEmojis: {
        type: OptionType.COMPONENT,
        description: "Export Emojis",
        render: (): Equicord.UiNode => ({
            type: "row",
            gap: 8,
            children: [{ type: "button", id: "we-export", label: "Export Emojis", variant: "secondary", size: "small", action: "export" }],
        }),
        onAction: action => {
            if (action === "export") {
                files.saveJson("whitelisted-emojis.json", JSON.stringify(loadWhitelist(), null, 2)).catch(() => {});
            }
        },
    },
    importEmojis: {
        type: OptionType.COMPONENT,
        description: "Import Emojis",
        render: (): Equicord.UiNode => ({
            type: "row",
            gap: 8,
            children: [{ type: "button", id: "we-import", label: "Import Emojis", variant: "secondary", size: "small", action: "import" }],
        }),
        onAction: action => {
            if (action === "import") {
                files
                    .pickJson()
                    .then(text => {
                        if (!text) return;
                        const parsed = JSON.parse(text);
                        if (Array.isArray(parsed)) saveWhitelist(parsed.map(String));
                    })
                    .catch(() => {});
            }
        },
    },
    resetEmojis: {
        type: OptionType.COMPONENT,
        description: "Reset Whitelisted Emojis",
        render: (): Equicord.UiNode => ({
            type: "row",
            gap: 8,
            children: [{ type: "button", id: "we-reset", label: "Reset Whitelist", variant: "danger", size: "small", action: "reset" }],
        }),
        onAction: action => {
            if (action === "reset") {
                saveWhitelist([]);
                if (!settings.store.disableToasts) native.showToast?.("Reset whitelisted emojis.");
            }
        },
    },
});

definePlugin({
    name: "WhitelistedEmojis",
    description: "Adds the ability to disable all message emojis except for a whitelisted set.",
    authors: [{ name: "creations", id: "209830981060788225" }],
    tags: ["Chat", "Emotes"],
    settings,

    stop() {
        draftEmoji = "";
    },

    gatewayBefore: {
        MESSAGE_CREATE(msg: Record<string, any>) {
            const list = loadWhitelist();
            if (list.length === 0 || typeof msg?.content !== "string") return;
            const allow = new Set(list);
            let next = msg.content;
            if (settings.store.serverEmojis) {
                next = next.replace(CUSTOM_EMOJI_RE, (full, name: string, id: string) =>
                    allow.has(id) || allow.has(name) || allow.has(full) ? full : "",
                );
            }
            if (settings.store.defaultEmojis) {
                next = next.replace(UNICODE_EMOJI_RE, ch => (allow.has(ch) ? ch : ""));
            }
            if (next !== msg.content) {
                msg.content = next;
                return msg;
            }
        },
    },
});
