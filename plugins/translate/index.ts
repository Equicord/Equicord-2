const { OptionType, definePlugin, definePluginSettings, RestAPI, native } = equicord;

const LANGUAGES = [
    { label: "Detect language", value: "auto" },
    { label: "English", value: "en" },
    { label: "Spanish", value: "es" },
    { label: "French", value: "fr" },
    { label: "German", value: "de" },
    { label: "Italian", value: "it" },
    { label: "Portuguese", value: "pt" },
    { label: "Russian", value: "ru" },
    { label: "Japanese", value: "ja" },
    { label: "Korean", value: "ko" },
    { label: "Chinese (Simplified)", value: "zh-CN" },
    { label: "Arabic", value: "ar" },
    { label: "Dutch", value: "nl" },
    { label: "Polish", value: "pl" },
    { label: "Turkish", value: "tr" },
] as const;

const OUTPUT_LANGUAGES = LANGUAGES.filter(l => l.value !== "auto");

async function translateText(text: string, from: string, to: string): Promise<string> {
    const service = settings.store.service;
    if (service === "deepl" || service === "deepl-pro") {
        const key = settings.store.deeplApiKey.trim();
        if (!key) throw new Error("DeepL API key is not configured.");
        const host = service === "deepl-pro" ? "api.deepl.com" : "api-free.deepl.com";
        const body: Record<string, unknown> = { text: [text], target_lang: to.toUpperCase().split("-")[0] };
        if (from && from !== "auto") body.source_lang = from.toUpperCase().split("-")[0];
        const res = await fetch(`https://${host}/v2/translate`, {
            method: "POST",
            headers: {
                Authorization: `DeepL-Auth-Key ${key}`,
                "Content-Type": "application/json",
            },
            body: JSON.stringify(body),
        });
        if (!res.ok) throw new Error(`DeepL HTTP ${res.status}`);
        const data = await res.json();
        return data?.translations?.[0]?.text ?? text;
    }

    const url =
        "https://translate.googleapis.com/translate_a/single?" +
        new URLSearchParams({
            client: "gtx",
            sl: from || "auto",
            tl: to || "en",
            dt: "t",
            dj: "1",
            source: "input",
            q: text,
        }).toString();
    const res = await fetch(url);
    if (!res.ok) throw new Error(`Google Translate HTTP ${res.status}`);
    const data = await res.json();
    const sentences = Array.isArray(data?.sentences) ? data.sentences : [];
    return sentences.map((s: any) => s?.trans ?? "").join("") || text;
}

const settings = definePluginSettings({
    receivedInput: {
        type: OptionType.STRING,
        description: "Language incoming messages are translated from",
        default: "auto",
        hidden: true,
    },
    receivedOutput: {
        type: OptionType.STRING,
        description: "Language incoming messages are translated to",
        default: "en",
        hidden: true,
    },
    sentInput: {
        type: OptionType.STRING,
        description: "Language your messages are translated from",
        default: "auto",
        hidden: true,
    },
    sentOutput: {
        type: OptionType.STRING,
        description: "Language your messages are translated to",
        default: "en",
        hidden: true,
    },
    service: {
        type: OptionType.SELECT,
        description: "Translation provider",
        options: [
            { label: "Google Translate", value: "google", default: true },
            { label: "DeepL Free - API key required", value: "deepl" },
            { label: "DeepL Pro - API key required", value: "deepl-pro" },
            { label: "Kagi Translate - API key required", value: "kagi" },
        ],
    },
    deeplApiKey: {
        type: OptionType.STRING,
        description: "Your DeepL API key (from deepl.com/your-account)",
        default: "",
    },
    kagiSession: {
        type: OptionType.STRING,
        description: "Your Kagi session token (from kagi.com/settings?p=user_details)",
        default: "",
    },
    autoTranslate: {
        type: OptionType.BOOLEAN,
        description: "Automatically translate your messages before sending.",
        default: false,
    },
    showAutoTranslateTooltip: {
        type: OptionType.BOOLEAN,
        description: "Show a tooltip on the chat bar button when a message is auto-translated",
        default: true,
    },
    manageTranslateSettings: {
        type: OptionType.COMPONENT,
        description: "Customize translation languages",
        render: (): Equicord.UiNode => ({
            type: "card",
            gap: 8,
            padding: 10,
            bordered: true,
            children: [
                { type: "heading", title: "Translation Languages", description: "Use /translate <text> or /translate <lang> <text> in chat, or enable Auto-Translate." },
                {
                    type: "row",
                    gap: 12,
                    children: [
                        { type: "text", text: "Sent From", size: 13, weight: 600, color: "muted", width: 136 },
                        { type: "select", id: "tr-sent-in", value: settings.store.sentInput, options: LANGUAGES, grow: true, action: "sentInput" },
                    ],
                },
                {
                    type: "row",
                    gap: 12,
                    children: [
                        { type: "text", text: "Sent To", size: 13, weight: 600, color: "muted", width: 136 },
                        { type: "select", id: "tr-sent-out", value: settings.store.sentOutput, options: OUTPUT_LANGUAGES, grow: true, action: "sentOutput" },
                    ],
                },
                {
                    type: "row",
                    gap: 12,
                    children: [
                        { type: "text", text: "Received From", size: 13, weight: 600, color: "muted", width: 136 },
                        { type: "select", id: "tr-recv-in", value: settings.store.receivedInput, options: LANGUAGES, grow: true, action: "receivedInput" },
                    ],
                },
                {
                    type: "row",
                    gap: 12,
                    children: [
                        { type: "text", text: "Received To", size: 13, weight: 600, color: "muted", width: 136 },
                        { type: "select", id: "tr-recv-out", value: settings.store.receivedOutput, options: OUTPUT_LANGUAGES, grow: true, action: "receivedOutput" },
                    ],
                },
            ],
        }),
        onAction: (action, value) => {
            if (!value) return;
            if (action === "sentInput") settings.store.sentInput = value;
            else if (action === "sentOutput") settings.store.sentOutput = value;
            else if (action === "receivedInput") settings.store.receivedInput = value;
            else if (action === "receivedOutput") settings.store.receivedOutput = value;
        },
    },
});

definePlugin({
    name: "Translate",
    description: "Translate messages with Google Translate, DeepL or Kagi.",
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "AshtonMemer", id: "373657230530052099" },
        { name: "koish1", id: "291089948709486593" },
    ],
    tags: ["Chat", "Utility"],
    settings,

    onBeforeMessageSend(channelId, message) {
        const raw = message.content?.trim();
        if (!raw) return;

        const cmd = raw.match(/^\/translate\s+([\s\S]+)$/i);
        if (cmd) {
            const text = cmd[1].trim();
            translateText(text, settings.store.sentInput, settings.store.sentOutput)
                .then(translated => RestAPI.post({ url: `/channels/${channelId}/messages`, body: { content: translated } }))
                .catch(err => native.showToast?.(`Translate failed: ${err?.message ?? err}`));
            return { cancel: true };
        }

        if (settings.store.autoTranslate && !raw.startsWith("/")) {
            translateText(raw, settings.store.sentInput, settings.store.sentOutput)
                .then(translated => RestAPI.post({ url: `/channels/${channelId}/messages`, body: { content: translated } }))
                .catch(() => RestAPI.post({ url: `/channels/${channelId}/messages`, body: { content: raw } }));
            return { cancel: true };
        }
    },
});
