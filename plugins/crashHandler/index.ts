const { OptionType, definePlugin, definePluginSettings } = equicord;

const settings = definePluginSettings({
    attemptToPreventCrashes: {
        type: OptionType.BOOLEAN,
        description: "Whether to attempt to prevent Discord crashes.",
        default: true,
    },
    attemptToNavigateToHome: {
        type: OptionType.BOOLEAN,
        description: "Whether to attempt to navigate to the home when preventing Discord crashes.",
        default: false,
    },
});

definePlugin({
    name: "CrashHandler",
    description: "Utility plugin for handling and possibly recovering from crashes without a restart",
    tags: ["Utility", "Developers"],
    authors: [{ name: "Nuckyz", id: "235834946571337729" }],
    enabledByDefault: true,
    settings,
});
