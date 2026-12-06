const { definePlugin, dataStore, commands, notices, messages } = equicord;

const KNOWN_KEY = "NewPluginsManager_knownPlugins";
let newlyDiscovered: string[] = [];

definePlugin({
    name: "NewPluginsManager",
    description: "Utility that notifies you when new plugins are added to Equicord",
    tags: ["Utility"],
    authors: [{ name: "Sqaaakoi", id: "259558259491340288" }],

    async start() {
        const current = Array.from(new Set(commands.list().map(c => c.plugin))).sort();
        const saved = await dataStore.get<string[]>(KNOWN_KEY);
        if (Array.isArray(saved) && saved.length > 0) {
            const known = new Set(saved);
            newlyDiscovered = current.filter(name => !known.has(name));
            if (newlyDiscovered.length > 0) {
                notices.show({
                    type: "INFO",
                    message: `${newlyDiscovered.length} new Equicord plugin(s) available: ${newlyDiscovered.slice(0, 5).join(", ")}`,
                    buttonText: "Dismiss",
                });
            }
        }
        await dataStore.set(KNOWN_KEY, current);
    },

    stop() {
        newlyDiscovered = [];
    },

    commands: [
        {
            name: "newplugins",
            description: "Show plugins newly detected since your previous session",
            execute(ctx) {
                messages.sendBotMessage(
                    ctx.channelId,
                    newlyDiscovered.length
                        ? `Newly discovered plugins: ${newlyDiscovered.join(", ")}`
                        : "No new plugins since last launch.",
                );
                return { cancel: true };
            },
        },
    ],
});
