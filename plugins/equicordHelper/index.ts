const { definePlugin, commands, ui, messages } = equicord;

definePlugin({
    name: "EquicordHelper",
    description: "Used to provide support and fix discord caused crashes.",
    tags: ["Utility"],
    authors: [
        { name: "thororen", id: "848339671629299742" },
        { name: "verticalsync.", id: "1280505961546649633" },
        { name: "hs50", id: "1120045713867423835" },
    ],

    commands: [
        {
            name: "supportinfo",
            description: "Print a concise Equicord diagnostic summary for support",
            execute(ctx) {
                const cmdCount = commands.list().length;
                const uiCounts = Object.values(ui.counts()).reduce((a, b) => a + b, 0);
                messages.sendBotMessage(
                    ctx.channelId,
                    `Equicord Phoenix Support Info — ${cmdCount} slash commands active, ${uiCounts} UI extensions registered.`,
                );
                return { cancel: true };
            },
        },
    ],
});
