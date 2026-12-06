const { definePlugin, commands, ui, messages, native } = equicord;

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
                const info = native.getDebugInfo?.();
                if (info) {
                    messages.sendBotMessage(ctx.channelId, info.summary);
                } else {
                    const cmdCount = commands.list().length;
                    const uiCounts = Object.values(ui.counts()).reduce((a, b) => a + b, 0);
                    messages.sendBotMessage(
                        ctx.channelId,
                        `Equicord Phoenix Support Info — ${cmdCount} slash commands active, ${uiCounts} UI extensions registered.`,
                    );
                }
                return { cancel: true };
            },
        },
        {
            name: "debuginfo",
            description: "Copy full Equicord support debug info (version, OS, enabled plugins) to clipboard",
            execute(ctx) {
                const info = native.getDebugInfo?.();
                if (!info) {
                    messages.sendBotMessage(ctx.channelId, "Debug info native is unavailable.");
                    return { cancel: true };
                }
                const block = `${info.summary}\nEnabled: ${info.enabledPlugins.join(", ")}`;
                native.copyToClipboard?.(block);
                messages.sendBotMessage(ctx.channelId, `Copied debug info to clipboard:\n${info.summary}`);
                return { cancel: true };
            },
        },
    ],
});
