import { getContextMessage } from "../viewRaw/messageContext";

const { OptionType, definePlugin, definePluginSettings, ui, messages, native, storage } = equicord;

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

type Translation = { text: string; source: string; };

const CHANNEL_OVERRIDES = "MessageTranslate_channelOverrides";
const translations = new Map<string, Promise<Translation>>();
const cleanups: (() => void)[] = [];

function translate(text: string): Promise<Translation> {
    const target = settings.store.targetLanguage.trim() || "en";
    const key = JSON.stringify([target, text]);
    const cached = translations.get(key);
    if (cached) return cached;

    const query = new URLSearchParams({ client: "gtx", sl: "auto", tl: target, dt: "t", dj: "1", q: text });
    const pending = fetch(`https://translate.googleapis.com/translate_a/single?${query}`)
        .then(async response => {
            if (!response.ok) throw new Error(`Translation HTTP ${response.status}`);
            const data = await response.json<{ src?: string; sentences?: { trans?: string; }[]; }>();
            const output = data.sentences?.map(sentence => sentence.trans ?? "").join("");
            if (!output) throw new Error("Empty translation");
            return { text: output, source: data.src || "unknown language" };
        })
        .catch(error => {
            if (translations.get(key) === pending) translations.delete(key);
            throw error;
        });
    translations.set(key, pending);
    if (translations.size > 100) {
        const oldest = translations.keys().next().value;
        if (oldest !== undefined) translations.delete(oldest);
    }
    return pending;
}

function translationBody(original: string, result: Translation): string {
    const indicator = settings.store.showIndicator ? `\n\nTranslated from ${result.source}` : "";
    switch (settings.store.showOriginal) {
        case "orig-in-subtext":
            return `${result.text}\n\nOriginal:\n${original}${indicator}`;
        case "trans-in-subtext":
            return `${original}\n\nTranslation:\n${result.text}${indicator}`;
        default:
            return result.text + indicator;
    }
}

definePlugin({
    name: "MessageTranslate",
    description: "Auto translate messages to your language with caching, per-channel toggles, and more options.",
    tags: ["Chat", "Utility"],
    authors: [{ name: "creations", id: "209830981060788225" }],
    settings,

    start() {
        cleanups.push(
            ui.contextMenus.add("channel-context", {
                icon: "icons/Language.svg",
                id: "vc-toggle-auto-translate",
                label: "Toggle Auto Translate",
                onClick({ channelId }) {
                    if (!channelId) return;
                    const overrides = storage.get<Record<string, boolean>>(CHANNEL_OVERRIDES, {});
                    const next = !(overrides[channelId] ?? settings.store.autoTranslate);
                    storage.set(CHANNEL_OVERRIDES, { ...overrides, [channelId]: next });
                    native.showToast?.(`Saved this channel's auto-translate preference: ${next ? "on" : "off"}.`, "info");
                },
            }),
            ui.messagePopover.add("message-translate", {
                icon: "icons/Language.svg",
                tooltip: "Translate Message",
                label: "Translate",
                async onClick(event) {
                    const msg = await getContextMessage(event);
                    const text = typeof msg?.content === "string" ? msg.content.trim() : "";
                    if (!text) {
                        native.showToast?.("MessageTranslate: no text in hovered message", "warning");
                        return;
                    }
                    try {
                        const result = await translate(text);
                        ui.modals.confirm({
                            title: "Message Translation",
                            body: translationBody(text, result),
                            confirmText: "Copy Translation",
                            onConfirm: () => { native.copyToClipboard?.(result.text); },
                        });
                    } catch {
                        native.showToast?.("MessageTranslate: translation request failed", "danger");
                    }
                },
            }),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
        translations.clear();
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
                void translate(text)
                    .then(result => messages.sendBotMessage(ctx.channelId, translationBody(text, result)))
                    .catch(() => messages.sendBotMessage(ctx.channelId, "MessageTranslate: translation request failed."));
                return { cancel: true };
            },
        },
    ],
});
