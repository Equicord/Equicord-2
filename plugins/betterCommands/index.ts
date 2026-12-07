const { OptionType, definePlugin, definePluginSettings, commands, messages, stores, RestAPI } = equicord;

const settings = definePluginSettings({
    autoFillArguments: {
        description: "Automatically fill command with all arguments instead of just required ones.",
        type: OptionType.BOOLEAN,
        default: true,
    },
});

function parseUserId(raw: string): string | null {
    const trimmed = raw.trim();
    const match = trimmed.match(/^<@!?(\d{17,20})>$/) ?? trimmed.match(/^(\d{17,20})$/);
    return match ? match[1] : null;
}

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
            usage: "/refresh [user|plugin]",
            execute(ctx) {
                const rawArg = ctx.rawArgs.trim();
                const userId = rawArg ? parseUserId(rawArg) : null;
                const channel = stores.channel(ctx.channelId);
                const guildId = channel?.guild_id ? String(channel.guild_id) : undefined;

                if (rawArg && !userId) {
                    const filter = rawArg.toLowerCase();
                    const all = commands.list();
                    const matched = all.filter(
                        c => c.plugin.toLowerCase().includes(filter) || c.name.toLowerCase().includes(filter),
                    );
                    const names = matched.map(c => `/${c.name}`).join(", ");
                    messages.sendBotMessage(
                        ctx.channelId,
                        matched.length > 0
                            ? `Refreshed ${matched.length} local command(s): ${names}`
                            : `No matching commands found for "${rawArg}".`,
                    );
                    return { cancel: true };
                }

                messages.sendBotMessage(ctx.channelId, { content: "Refreshing application commands..." });

                void (async () => {
                    try {
                        const refreshed: string[] = [];
                        const requests: Array<Promise<void>> = [
                            RestAPI.get({ url: `/channels/${ctx.channelId}/application-command-index` })
                                .then(res => {
                                    const count = Array.isArray(res.body?.application_commands) ? res.body.application_commands.length : 0;
                                    refreshed.push(`channel (${count})`);
                                }),
                        ];

                        if (guildId) {
                            requests.push(
                                RestAPI.get({ url: `/guilds/${guildId}/application-command-index` })
                                    .then(res => {
                                        const count = Array.isArray(res.body?.application_commands) ? res.body.application_commands.length : 0;
                                        refreshed.push(`guild (${count})`);
                                    }),
                            );
                        }

                        if (userId) {
                            let target = stores.user(userId);
                            if (!target) {
                                try {
                                    const userRes = await RestAPI.get<Record<string, any>>({ url: `/users/${userId}` });
                                    if (userRes.ok && userRes.body) target = userRes.body;
                                } catch { }
                            }
                            const url = target?.bot
                                ? `/applications/${userId}/commands`
                                : "/users/@me/application-command-index";
                            requests.push(
                                RestAPI.get({ url })
                                    .then(res => {
                                        const list = Array.isArray(res.body)
                                            ? res.body
                                            : Array.isArray(res.body?.application_commands)
                                                ? res.body.application_commands
                                                : [];
                                        refreshed.push(`${target?.bot ? "application" : "user"} (${list.length})`);
                                    }),
                            );
                        }

                        const results = await Promise.allSettled(requests);
                        const ok = results.some(r => r.status === "fulfilled");
                        const localCount = commands.list().length;
                        if (ok) {
                            messages.sendBotMessage(ctx.channelId, {
                                content: `Commands refreshed successfully! (${refreshed.join(", ")}; ${localCount} local Equicord command(s))`,
                            });
                        } else {
                            const firstErr = results.find((r): r is PromiseRejectedResult => r.status === "rejected")?.reason;
                            console.error("[Refresh Command] Error refreshing commands:", firstErr);
                            messages.sendBotMessage(ctx.channelId, {
                                content: "Failed to refresh commands. Check the console for details.",
                            });
                        }
                    } catch (err) {
                        console.error("[Refresh Command] Error refreshing commands:", err);
                        messages.sendBotMessage(ctx.channelId, {
                            content: "Failed to refresh commands. Check the console for details.",
                        });
                    }
                })();

                return { cancel: true };
            },
        },
    ],
});
