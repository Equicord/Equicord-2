const { OptionType, definePlugin, definePluginSettings } = equicord;

const settings = definePluginSettings({
    theme: {
        type: OptionType.SELECT,
        description: "Default themes",
        options: [
            { label: "Dark Plus", value: "dark-plus", default: true },
            { label: "Light Plus", value: "light-plus" },
            { label: "Dracula", value: "dracula" },
            { label: "GitHub Dark", value: "github-dark" },
            { label: "GitHub Light", value: "github-light" },
            { label: "Monokai", value: "monokai" },
            { label: "Nord", value: "nord" },
            { label: "One Dark Pro", value: "one-dark-pro" },
            { label: "Catppuccin Mocha", value: "catppuccin-mocha" },
            { label: "Tokyo Night", value: "tokyo-night" },
        ],
    },
    customTheme: {
        type: OptionType.STRING,
        description: "A link to a custom vscode theme",
        default: "",
    },
    tryDiscordHighlighter: {
        type: OptionType.SELECT,
        description: "Use the more lightweight default Discord highlighter and theme.",
        options: [
            { label: "Never", value: "NEVER" },
            { label: "Prefer Shiki instead of Discord's highlighter", value: "SECONDARY", default: true },
            { label: "Prefer Discord's highlighter instead of Shiki", value: "PRIMARY" },
            { label: "Always", value: "ALWAYS" },
        ],
    },
    ignoredLanguages: {
        type: OptionType.STRING,
        description: "Comma separated list of languages to leave to Discord's default codeblocks",
        default: "ansi",
    },
    useDevIcon: {
        type: OptionType.SELECT,
        description: "How to show language icons on codeblocks",
        options: [
            { label: "Disabled", value: "DISABLED" },
            { label: "Colorless", value: "GREYSCALE", default: true },
            { label: "Colored", value: "COLOR" },
        ],
    },
    bgOpacity: {
        type: OptionType.SLIDER,
        description: "Background opacity",
        markers: [0, 20, 40, 60, 80, 100],
        default: 100,
    },
});

definePlugin({
    name: "ShikiCodeblocks",
    description: "Brings vscode-style codeblocks into Discord, powered by Shiki",
    tags: ["Appearance", "Chat", "Customisation"],
    authors: [{ name: "Vap0r1ze", id: "454072114492866560" }],
    settings,
});
