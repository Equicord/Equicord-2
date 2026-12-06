const { OptionType, definePlugin, definePluginSettings, storage, native } = equicord;

const OVERRIDES_KEY = "soundOverrides";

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
});
