const { OptionType, definePlugin, definePluginSettings, commands, messages } = equicord;

const settings = definePluginSettings({
    autoFillArguments: {
        description: "Automatically fill command with all arguments instead of just required ones.",
        type: OptionType.BOOLEAN,
        default: true,
    },
});

definePlugin({
    name: "BetterCommands",
    description: "Enhances the command system with miscellaneous improvements.",
    tags: ["Appearance", "Commands", "Shortcuts"],
    authors: [{ name: "thororen", id: "848339671629299742" }],
    settings,

    commands: [
        {
            name: "refresh",
            description: "Refreshes the specified applications commands locally",
            usage: "/refresh [plugin]",
            execute(ctx) {
                const filter = ctx.rawArgs.trim().toLowerCase();
                const all = commands.list();
                const matched = filter
                    ? all.filter(c => c.plugin.toLowerCase().includes(filter) || c.name.toLowerCase().includes(filter))
                    : all;
                const names = matched.map(c => `/${c.name}`).join(", ");
                messages.sendBotMessage(
                    ctx.channelId,
                    matched.length > 0
                        ? `Refreshed ${matched.length} local command(s): ${names}`
                        : `No matching commands found for "${filter}".`,
                );
                return { cancel: true };
            },
        },
    ],
});
