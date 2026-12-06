const { OptionType, definePlugin, definePluginSettings, styles, messages } = equicord;

const settings = definePluginSettings({
    includeLocal: {
        type: OptionType.BOOLEAN,
        description: "Include local themes",
        default: true,
    },
    includeOnline: {
        type: OptionType.BOOLEAN,
        description: "Include online themes",
        default: true,
    },
    sortOrder: {
        type: OptionType.SELECT,
        description: "Sort method",
        options: [
            { label: "A-Z", value: "alphabetical", default: true },
            { label: "Z-A", value: "reverse" },
            { label: "Recent", value: "recent" },
        ],
    },
    autoRefresh: {
        type: OptionType.BOOLEAN,
        description: "Auto-refresh theme list when changes are detected",
        default: true,
    },
    showNotifications: {
        type: OptionType.BOOLEAN,
        description: "Show notifications when themes are added/removed",
        default: true,
    },
});

definePlugin({
    name: "QuickThemeSwitcher",
    description: "Quickly switch between themes using keyboard shortcuts.",
    tags: ["Appearance", "Utility"],
    authors: [{ name: "prism", id: "390884143749136386" }],
    settings,

    commands: [
        {
            name: "themeswitch",
            description: "List local themes available in Equicord's themes folder",
            execute(ctx) {
                const themes = settings.store.includeLocal ? styles.listThemes() : [];
                const sorted =
                    settings.store.sortOrder === "reverse"
                        ? [...themes].sort((a, b) => b.localeCompare(a))
                        : settings.store.sortOrder === "alphabetical"
                          ? [...themes].sort((a, b) => a.localeCompare(b))
                          : themes;
                messages.sendBotMessage(
                    ctx.channelId,
                    sorted.length ? `Available local themes (${sorted.length}): ${sorted.join(", ")}` : "No local themes found."
                );
                return { cancel: true };
            },
        },
    ],
});
