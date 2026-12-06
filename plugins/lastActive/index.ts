const { definePlugin, ui, stores, messages, RestAPI, native } = equicord;

const cleanups: (() => void)[] = [];

function buildLink(guildId: string | null | undefined, channelId: string, messageId: string): string {
    return `https://discord.com/channels/${guildId || "@me"}/${channelId}/${messageId}`;
}

definePlugin({
    name: "LastActive",
    description: "A plugin to jump to last active message from yourself or another user in a channel/server.",
    tags: ["Chat", "Utility"],
    authors: [{ name: "Crxa", id: "711604934201704469" }],

    start() {
        cleanups.push(
            ui.contextMenus.add("user-context", { id: "vc-last-active-user", label: "Jump to Last Active Message" }),
            ui.contextMenus.add("channel-context", { id: "vc-last-active-channel", label: "Jump to My Last Message" }),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },

    commands: [
        {
            name: "lastactive",
            description: "Find the most recent message from a user in this channel or server",
            usage: "/lastactive [userId]",
            execute(ctx) {
                const userId = ctx.args[0]?.replace(/\D/g, "") || stores.me()?.id || "";
                if (!userId) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /lastactive [userId]");
                    return { cancel: true };
                }
                const ch = stores.channel(ctx.channelId);
                const guildId: string | null = ch?.guild_id ?? null;

                // Fast path: check cached messages in this channel first
                const recent = stores.messages(ctx.channelId, 100);
                for (let i = recent.length - 1; i >= 0; i--) {
                    if (recent[i]?.author?.id === userId && recent[i]?.id) {
                        const url = buildLink(guildId, ctx.channelId, String(recent[i].id));
                        native.copyToClipboard?.(url);
                        messages.sendBotMessage(ctx.channelId, `Last active message by ${userId}: ${url}`);
                        return { cancel: true };
                    }
                }

                // Fallback: Discord search REST endpoint
                const searchUrl = guildId
                    ? `/guilds/${guildId}/messages/search`
                    : `/channels/${ctx.channelId}/messages/search`;
                void RestAPI.get({
                    url: searchUrl,
                    query: { author_id: userId, sort_by: "timestamp", sort_order: "desc" },
                })
                    .then(res => {
                        const msg = res.body?.messages?.[0]?.[0];
                        if (!msg?.id) {
                            messages.sendBotMessage(ctx.channelId, `No recent messages found for user ${userId}.`);
                            return;
                        }
                        const url = buildLink(guildId, String(msg.channel_id || ctx.channelId), String(msg.id));
                        native.copyToClipboard?.(url);
                        messages.sendBotMessage(ctx.channelId, `Last active message by ${userId}: ${url}`);
                    })
                    .catch(() => {
                        messages.sendBotMessage(ctx.channelId, `Could not search last active message for ${userId}.`);
                    });
                return { cancel: true };
            },
        },
    ],
});
