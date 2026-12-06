const { OptionType, definePlugin, definePluginSettings, storage, styles } = equicord;

const COLOR_KEY = "color";
const DEFAULT_COLOR = "313338";
const STYLE_ID = "client-theme-color";

function applyThemeColor(hex: string) {
    const clean = hex.replace(/^#/, "").trim() || DEFAULT_COLOR;
    styles.register(STYLE_ID, `:root { --equicord-client-theme: #${clean}; }`);
}

const settings = definePluginSettings({
    color: {
        type: OptionType.COMPONENT,
        description: "Client theme base hex color",
        render(): Equicord.UiNode {
            return {
                type: "input",
                id: "client-theme-color",
                value: storage.get<string>(COLOR_KEY, DEFAULT_COLOR),
                placeholder: DEFAULT_COLOR,
                action: "set-color",
            };
        },
        onAction(action: string, value?: string) {
            if (action === "set-color" && typeof value === "string") {
                const clean = value.replace(/^#/, "").trim() || DEFAULT_COLOR;
                storage.set(COLOR_KEY, clean);
                applyThemeColor(clean);
            }
        },
    },
    resetColor: {
        type: OptionType.COMPONENT,
        description: "Reset client theme color to default",
        render(): Equicord.UiNode {
            return {
                type: "button",
                id: "client-theme-reset",
                label: "Reset Theme Color",
                action: "reset-color",
            };
        },
        onAction(action: string) {
            if (action === "reset-color") {
                storage.set(COLOR_KEY, DEFAULT_COLOR);
                applyThemeColor(DEFAULT_COLOR);
            }
        },
    },
});

definePlugin({
    name: "ClientTheme",
    description: "Recreation of the old client theme experiment. Add a color to your Discord client theme",
    tags: ["Appearance", "Customisation"],
    authors: [{ name: "Nuckyz", id: "235834946571337729" }],
    settings,

    start() {
        applyThemeColor(storage.get<string>(COLOR_KEY, DEFAULT_COLOR));
    },

    stop() {
        styles.unregister(STYLE_ID);
    },
});
