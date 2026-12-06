const { OptionType, definePlugin, definePluginSettings, storage } = equicord;

const HOTKEY_KEY = "hotkey";

const settings = definePluginSettings({
    hotkey: {
        description: "The hotkey to open the command palette.",
        type: OptionType.COMPONENT,
        render(): Equicord.UiNode {
            const keys = storage.get<string[]>(HOTKEY_KEY, ["Control", "Shift", "P"]);
            return {
                type: "input",
                id: "kb-nav-hotkey",
                value: Array.isArray(keys) ? keys.join(" + ") : "Control + Shift + P",
                placeholder: "Control + Shift + P",
                action: "set-hotkey",
            };
        },
        onAction(action: string, value?: string) {
            if (action === "set-hotkey" && typeof value === "string") {
                const parsed = value.split("+").map(s => s.trim()).filter(Boolean);
                storage.set(HOTKEY_KEY, parsed.length ? parsed : ["Control", "Shift", "P"]);
            }
        },
    },
    allowMouseControl: {
        description: "Allow the mouse to control the command palette.",
        type: OptionType.BOOLEAN,
        default: true,
    },
});

definePlugin({
    name: "KeyboardNavigation",
    description: "Allows you to navigate the UI with a keyboard.",
    tags: ["Accessibility", "Shortcuts"],
    authors: [{ name: "Ethan", id: "721717126523781240" }],
    settings,
});
