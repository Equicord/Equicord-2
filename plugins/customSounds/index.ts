const { OptionType, definePlugin, definePluginSettings, storage, native, audio, messages } = equicord;

const OVERRIDES_KEY = "soundOverrides";

function syncRules() {
    audio.clearRules();
    const overrides = storage.get<Record<string, string>>(OVERRIDES_KEY, {});
    for (const [needle, replacement] of Object.entries(overrides)) {
        if (needle && replacement?.startsWith("https://")) {
            try {
                audio.setUrlRewrite(needle, replacement);
            } catch { }
        }
    }
}

const settings = definePluginSettings({
    soundpack: {
        type: OptionType.SELECT,
        description: "Soundpack to use instead of the one set in Discord.",
        options: [
            { label: "Discord Default", value: "", default: true },
            { label: "Classic", value: "classic" },
            { label: "Halloween", value: "halloween" },
            { label: "Winter Holiday", value: "winter_holiday" },
            { label: "Discodo", value: "discodo" },
        ],
    },
    overrides: {
        type: OptionType.COMPONENT,
        description: "Custom sound overrides",
        render(): Equicord.UiNode {
            const overrides = storage.get<Record<string, string>>(OVERRIDES_KEY, {});
            const count = Object.keys(overrides).length;
            return {
                type: "stack",
                children: [
                    { type: "text", text: `Active custom sound overrides: ${count}`, size: 12, color: "muted" },
                    { type: "button", id: "cs-reset", label: "Reset All Overrides", variant: "danger", action: "reset" },
                ],
            };
        },
        onAction(action: string) {
            if (action === "reset") {
                storage.set(OVERRIDES_KEY, {});
                syncRules();
                native.showToast?.("All overrides reset successfully!");
            }
        },
    },
});

definePlugin({
    name: "CustomSounds",
    description: "Customize Discord's sounds.",
    tags: ["Customisation", "Notifications", "Voice"],
    authors: [
        { name: "ScattrdBlade", id: "678007540608532491" },
        { name: "TheKodeToad", id: "706152404072267788" },
    ],
    settings,

    start() {
        syncRules();
    },

    stop() {
        audio.clearRules();
    },

    commands: [
        {
            name: "customsound",
            description: "Set or clear a custom sound override (usage: /customsound set <match> <https-url> | clear)",
            execute(ctx) {
                const sub = (ctx.args[0] || "").toLowerCase();
                if (sub === "set" && ctx.args[1] && ctx.args[2]?.startsWith("https://")) {
                    const overrides = { ...storage.get<Record<string, string>>(OVERRIDES_KEY, {}) };
                    overrides[ctx.args[1]] = ctx.args[2];
                    storage.set(OVERRIDES_KEY, overrides);
                    syncRules();
                    messages.sendBotMessage(ctx.channelId, `Custom sound override saved for "${ctx.args[1]}".`);
                } else if (sub === "clear") {
                    storage.set(OVERRIDES_KEY, {});
                    syncRules();
                    messages.sendBotMessage(ctx.channelId, "Cleared all custom sound overrides.");
                } else {
                    const count = Object.keys(storage.get<Record<string, string>>(OVERRIDES_KEY, {})).length;
                    messages.sendBotMessage(ctx.channelId, `CustomSounds: ${count} override(s). Usage: /customsound set <match> <https-url>`);
                }
                return { cancel: true };
            },
        },
    ],
});
