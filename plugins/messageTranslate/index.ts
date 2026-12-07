const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, native } = equicord;

const settings = definePluginSettings({
    targetLanguage: {
        type: OptionType.STRING,
        description: "Target language code for translations (e.g. en, es, fr, de, ja).",
        default: "en",
    },
    excludedLanguages: {
        type: OptionType.STRING,
        description: "Language codes to exclude from translation (e.g. en, es, fr, de, ja).",
        default: "en",
    },
    confidenceRequirement: {
        type: OptionType.SLIDER,
        description: "Minimum confidence (0 to 1) required to show a translation.",
        markers: [0, 0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9, 1],
        default: 0.8,
    },
    autoTranslate: {
        type: OptionType.BOOLEAN,
        description: "Automatically translate messages as they appear.",
        default: true,
    },
    skipOwnMessages: {
        type: OptionType.BOOLEAN,
        description: "Do not translate your own messages.",
        default: true,
    },
    skipBotMessages: {
        type: OptionType.BOOLEAN,
        description: "Do not translate bot messages.",
        default: false,
    },
    ignoredGuilds: {
        type: OptionType.STRING,
        description: "Comma-separated list of server IDs to not translate in.",
        default: "",
    },
    ignoredChannels: {
        type: OptionType.STRING,
        description: "Comma-separated list of channel IDs to not translate in.",
        default: "",
    },
    ignoredUsers: {
        type: OptionType.STRING,
        description: "Comma-separated list of user IDs to not translate.",
        default: "",
    },
    showIndicator: {
        type: OptionType.BOOLEAN,
        description: "Append a small (translated) indicator to translated messages.",
        default: true,
    },
    showOriginal: {
        type: OptionType.SELECT,
        description: "Show the original and translated text.",
        options: [
            { label: "Don't show original.", value: "no-orig", default: true },
            { label: "Show original in subtext", value: "orig-in-subtext" },
            { label: "Show original message, translation in subtext", value: "trans-in-subtext" },
        ],
    },
});

const cleanups: (() => void)[] = [];

definePlugin({
    name: "MessageTranslate",
    description: "Auto translate messages to your language with caching, per-channel toggles, and more options.",
    tags: ["Chat", "Utility"],
    authors: [{ name: "creations", id: "209830981060788225" }],
    settings,

    start() {
        cleanups.push(
            ui.contextMenus.add("channel-context", {
                id: "vc-toggle-auto-translate",
                label: "Toggle Auto Translate",
                onClick: () => {
                    const next = !settings.store.autoTranslate;
                    settings.store.autoTranslate = next;
                    native.showToast?.(`Auto Translate: ${next ? "ON" : "OFF"}`, next ? 1 : 0);
                },
            }),
            ui.messagePopover.add("message-translate", {
                label: "Translate",
                onClick(event) {
                    const msg = (event.channelId && event.messageId && stores.message(event.channelId, event.messageId))
                        || (event.channelId && stores.messages(event.channelId, 1)[0])
                        || undefined;
                    const text = typeof msg?.content === "string" ? msg.content.trim() : "";
                    if (!text) {
                        native.showToast?.("MessageTranslate: no text in hovered message", "warning");
                        return;
                    }
                    const tl = encodeURIComponent(settings.store.targetLanguage || "en");
                    const url = `https://translate.googleapis.com/translate_a/single?client=gtx&sl=auto&tl=${tl}&dt=t&q=${encodeURIComponent(text)}`;
                    void fetch(url)
                        .then(r => r.json<any>())
                        .then(data => {
                            const out = Array.isArray(data?.[0]) ? data[0].map((s: any) => s?.[0] ?? "").join("") : "";
                            if (!out) { native.showToast?.("MessageTranslate: empty response", "warning"); return; }
                            ui.modals.alert(`Translation (${settings.store.targetLanguage || "en"})`, `${out}\n\nOriginal:\n${text}`);
                        })
                        .catch(() => native.showToast?.("MessageTranslate: request failed", "danger"));
                },
            }),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },

    commands: [
        {
            name: "mtranslate",
            description: "Translate text into your configured target language",
            usage: "/mtranslate <text>",
            execute(ctx) {
                const text = ctx.rawArgs.trim();
                if (!text) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /mtranslate <text>");
                    return { cancel: true };
                }
                const tl = encodeURIComponent(settings.store.targetLanguage || "en");
                const url = `https://translate.googleapis.com/translate_a/single?client=gtx&sl=auto&tl=${tl}&dt=t&q=${encodeURIComponent(text)}`;
                void fetch(url)
                    .then(r => r.json<any>())
                    .then(data => {
                        const out = Array.isArray(data?.[0]) ? data[0].map((s: any) => s?.[0] ?? "").join("") : "";
                        const tag = settings.store.showIndicator ? " (translated)" : "";
                        messages.sendBotMessage(ctx.channelId, out ? `${out}${tag}` : "MessageTranslate: empty response.");
                    })
                    .catch(() => {
                        messages.sendBotMessage(ctx.channelId, "MessageTranslate: translation request failed.");
                    });
                return { cancel: true };
            },
        },
    ],
});
