const { OptionType, definePlugin, definePluginSettings, ui, messages, stores, native } = equicord;

const settings = definePluginSettings({
    target: {
        type: OptionType.STRING,
        description: "Target language",
        default: "en",
        restartNeeded: true,
    },
    toki: {
        type: OptionType.BOOLEAN,
        description: "Enable Toki Pona",
        default: true,
        restartNeeded: true,
    },
    sitelen: {
        type: OptionType.BOOLEAN,
        description: "Enable Sitelen Pona",
        default: true,
        restartNeeded: true,
    },
    shavian: {
        type: OptionType.BOOLEAN,
        description: "Enable Shavian",
        default: true,
        restartNeeded: true,
    },
});

const TOKI_DICT: Record<string, string> = {
    toki: "hello/speak",
    pona: "good/simple",
    mi: "I/me",
    sina: "you",
    ona: "he/she/they",
    jan: "person",
    suno: "sun/light",
    mun: "moon/star",
    telo: "water/liquid",
    moku: "eat/food",
    lape: "sleep/rest",
    olin: "love",
    ike: "bad/complex",
    mute: "many/much",
    lili: "small/little",
    suli: "big/important",
    lon: "at/in/exist",
    tawa: "to/going",
    li: "(predicate)",
    e: "(object)",
};

function translateTokiPona(text: string): string {
    return text
        .split(/\s+/)
        .map(w => {
            const clean = w.toLowerCase().replace(/[^a-z]/g, "");
            return TOKI_DICT[clean] ?? w;
        })
        .join(" ");
}

async function translateText(text: string): Promise<{ label: string; output: string; }> {
    const words = text.toLowerCase().split(/\s+/).filter(Boolean);
    const tokiHits = words.filter(w => Boolean(TOKI_DICT[w.replace(/[^a-z]/g, "")])).length;
    if (settings.store.toki && words.length > 0 && tokiHits / words.length >= 0.5) {
        return { label: "Toki Pona gloss", output: translateTokiPona(text) };
    }
    const tl = encodeURIComponent(settings.store.target || "en");
    const url = `https://translate.googleapis.com/translate_a/single?client=gtx&sl=auto&tl=${tl}&dt=t&q=${encodeURIComponent(text)}`;
    const res = await fetch(url);
    const data = await res.json<any>();
    const out = Array.isArray(data?.[0]) ? data[0].map((s: any) => s?.[0] ?? "").join("") : "";
    return { label: `→ ${settings.store.target || "en"}`, output: out };
}

function handleTranslateClick(event: Equicord.UiClickEvent): void {
    const msg = event.channelId && event.messageId
        ? stores.message(event.channelId, event.messageId)
        : undefined;
    const text = String(msg?.content || "").trim() || (native.readClipboard?.() || "").trim();
    if (!text) {
        native.showToast?.("Translate+: no message text to translate.", "warning");
        return;
    }
    void translateText(text)
        .then(({ label, output }) => {
            if (!output) {
                native.showToast?.("Translate+: empty translation response.", "warning");
                return;
            }
            ui.modals.confirm({
                title: `Translate+ (${label})`,
                body: output,
                confirmText: "Copy Translation",
                onConfirm() {
                    native.copyToClipboard?.(output);
                    native.showToast?.("Translate+: copied translation to clipboard.", "success");
                },
            });
        })
        .catch(() => {
            native.showToast?.("Translate+: translation request failed.", "danger");
        });
}

const cleanups: (() => void)[] = [];

definePlugin({
    name: "TranslatePlus",
    description: "Vencord's translate plugin but with support for artistic languages!",
    tags: ["Chat", "Utility"],
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "Prince527", id: "364105797162237952" },
    ],
    settings,

    start() {
        cleanups.push(
            ui.contextMenus.add("message", { id: "vc-translate-plus", label: "Translate+", onClick: handleTranslateClick }),
            ui.messagePopover.add("translate-plus", { label: "Translate+", onClick: handleTranslateClick }),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },

    commands: [
        {
            name: "translateplus",
            description: "Translate text (including Toki Pona glossing or Google Translate fallback)",
            usage: "/translateplus <text>",
            execute(ctx) {
                const text = ctx.rawArgs.trim();
                if (!text) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /translateplus <text>");
                    return { cancel: true };
                }
                const words = text.toLowerCase().split(/\s+/).filter(Boolean);
                const tokiHits = words.filter(w => Boolean(TOKI_DICT[w.replace(/[^a-z]/g, "")])).length;
                if (settings.store.toki && words.length > 0 && tokiHits / words.length >= 0.5) {
                    messages.sendBotMessage(ctx.channelId, `Toki Pona gloss: ${translateTokiPona(text)}`);
                    return { cancel: true };
                }
                const tl = encodeURIComponent(settings.store.target || "en");
                const url = `https://translate.googleapis.com/translate_a/single?client=gtx&sl=auto&tl=${tl}&dt=t&q=${encodeURIComponent(text)}`;
                void fetch(url)
                    .then(r => r.json<any>())
                    .then(data => {
                        const out = Array.isArray(data?.[0]) ? data[0].map((s: any) => s?.[0] ?? "").join("") : "";
                        messages.sendBotMessage(ctx.channelId, out || "Translate+: empty translation response.");
                    })
                    .catch(() => {
                        messages.sendBotMessage(ctx.channelId, "Translate+: translation request failed.");
                    });
                return { cancel: true };
            },
        },
    ],
});
