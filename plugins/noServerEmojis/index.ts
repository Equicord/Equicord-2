const { OptionType, definePlugin, definePluginSettings } = equicord;

const settings = definePluginSettings({
    shownEmojis: {
        description: "The types of emojis to show in the autocomplete menu.",
        type: OptionType.SELECT,
        options: [
            { label: "Only unicode emojis", value: "onlyUnicode", default: true },
            { label: "Unicode emojis and server emojis from current server", value: "currentServer" },
            { label: "Unicode emojis and all server emojis (Discord default)", value: "all" },
        ],
    },
});

definePlugin({
    name: "NoServerEmojis",
    description: "Do not show server emojis in the autocomplete menu.",
    authors: [{ name: "UlyssesZhan", id: "586808226058862623" }],
    tags: ["Emotes", "Servers"],
    settings,

    gatewayBefore: {
        READY(data: Record<string, any>) {
            if (settings.store.shownEmojis !== "onlyUnicode" || !Array.isArray(data?.guilds)) return;
            let changed = false;
            for (const g of data.guilds) {
                if (Array.isArray(g?.emojis) && g.emojis.length > 0) {
                    g.emojis = [];
                    changed = true;
                }
            }
            if (changed) return data;
        },
        GUILD_CREATE(g: Record<string, any>) {
            if (settings.store.shownEmojis === "onlyUnicode" && Array.isArray(g?.emojis) && g.emojis.length > 0) {
                g.emojis = [];
                return g;
            }
        },
    },
});
