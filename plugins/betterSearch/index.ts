const { definePlugin, stores, messages, RestAPI } = equicord;

definePlugin({
    name: "BetterSearch",
    description: "Allows you to use channel message search options that aren't normally available",
    tags: ["Chat", "Utility"],
    authors: [{ name: "theo", id: "1081551899397992509" }],

    commands: [
        {
            name: "search",
            description: "Search messages in the current channel or server via Discord's search API",
            usage: "/search <query>",
            execute(ctx) {
                const query = ctx.rawArgs.trim();
                if (!query) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /search <query>");
                    return { cancel: true };
                }
                const guildId = stores.channel(ctx.channelId)?.guild_id;
                const url = guildId
                    ? `/guilds/${guildId}/messages/search`
                    : `/channels/${ctx.channelId}/messages/search`;
                void RestAPI.get({
                    url,
                    query: guildId ? { channel_id: ctx.channelId, content: query } : { content: query },
                })
                    .then(res => {
                        const groups: any[] = Array.isArray(res.body?.messages) ? res.body.messages : [];
                        const lines = groups.slice(0, 5).map(g => {
                            const m = Array.isArray(g) ? g[0] : g;
                            return `• ${m?.author?.username || "?"}: ${String(m?.content || "").slice(0, 80)}`;
                        });
                        messages.sendBotMessage(
                            ctx.channelId,
                            lines.length ? `Search results for "${query}":\n${lines.join("\n")}` : `No results for "${query}".`,
                        );
                    })
                    .catch(() => {
                        messages.sendBotMessage(ctx.channelId, `BetterSearch: search failed for "${query}".`);
                    });
                return { cancel: true };
            },
        },
    ],
});
