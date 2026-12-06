const { OptionType, definePlugin, definePluginSettings, styles } = equicord;

const STYLE_ID = "font-loader-google";

function applyFont(family: string) {
    const clean = family.trim();
    if (!clean) {
        styles.unregister(STYLE_ID);
        return;
    }
    const url = `https://fonts.googleapis.com/css2?family=${encodeURIComponent(clean)}&display=swap`;
    const codeCss = settings.store.applyOnCodeBlocks ? `--font-code: "${clean}", monospace;` : "";
    styles.register(
        STYLE_ID,
        `@import url("${url}"); :root { --font-primary: "${clean}", sans-serif; --font-display: "${clean}", sans-serif; ${codeCss} }`
    );
}

const settings = definePluginSettings({
    selectedFont: {
        type: OptionType.STRING,
        description: "Currently selected font",
        default: "",
        hidden: true,
    },
    fontSearch: {
        type: OptionType.COMPONENT,
        description: "Search and select Google Fonts",
        render(): Equicord.UiNode {
            return {
                type: "stack",
                children: [
                    {
                        type: "input",
                        id: "font-loader-input",
                        value: settings.store.selectedFont,
                        placeholder: "Google Font family (e.g. Inter, JetBrains Mono)",
                        action: "set-font",
                    },
                    { type: "button", id: "font-loader-clear", label: "Reset Font", action: "clear-font" },
                ],
            };
        },
        onAction(action: string, value?: string) {
            if (action === "set-font" && typeof value === "string") {
                settings.store.selectedFont = value.trim();
                applyFont(settings.store.selectedFont);
            } else if (action === "clear-font") {
                settings.store.selectedFont = "";
                applyFont("");
            }
        },
    },
    applyOnCodeBlocks: {
        type: OptionType.BOOLEAN,
        description: "Apply the font to code blocks",
        default: false,
    },
});

definePlugin({
    name: "FontLoader",
    description: "Loads any font from Google Fonts",
    tags: ["Appearance", "Customisation"],
    authors: [{ name: "vMohammad", id: "840854894881538079" }],
    settings,

    start() {
        applyFont(settings.store.selectedFont);
    },

    stop() {
        styles.unregister(STYLE_ID);
    },
});
