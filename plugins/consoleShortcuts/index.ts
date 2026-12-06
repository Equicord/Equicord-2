const { definePlugin, messages } = equicord;

definePlugin({
    name: "ConsoleShortcuts",
    description: "Adds shorter Aliases for many things on the window. Run `shortcutList` for a list.",
    tags: ["Developers", "Console", "Shortcuts", "Utility"],
    authors: [{ name: "V", id: "343383572805058560" }],

    commands: [
        {
            name: "shortcutlist",
            description: "List available Equicord bridge runtime namespaces",
            execute(ctx) {
                const keys = Object.keys(equicord).sort().join(", ");
                messages.sendBotMessage(ctx.channelId, `Equicord runtime APIs: ${keys}`);
                return { cancel: true };
            },
        },
    ],
});
