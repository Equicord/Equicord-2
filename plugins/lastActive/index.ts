const { definePlugin, ui, stores, messages, RestAPI, native } = equicord;

const cleanups: (() => void)[] = [];

function buildLink(guildId: string | null | undefined, channelId: string, messageId: string): string {
    return `https://discord.com/channels/${guildId || "@me"}/${channelId}/${messageId}`;
}

function findLastActive(
    userId: string,
    channelId: string | undefined,
    guildId: string | null | undefined,
    replyToChannel?: string,
) {
    if (!userId) {
        if (replyToChannel) messages.sendBotMessage(replyToChannel, "Usage: /lastactive [userId]");
        else native.showToast?.("LastActive: no target user.", "warning");
        return;
    }

    const resolvedGuildId: string | null = guildId ?? (channelId ? (stores.channel(channelId)?.guild_id ?? null) : null);

    const searchUrl = resolvedGuildId
        ? `/guilds/${resolvedGuildId}/messages/search`
        : channelId
            ? `/channels/${channelId}/messages/search`
            : null;
    if (!searchUrl) {
        native.showToast?.("LastActive: open a channel or server first.", "warning");
        return;
    }

    void RestAPI.get({
        url: searchUrl,
        query: { author_id: userId, channel_id: channelId, sort_by: "timestamp", sort_order: "desc", offset: 0 },
    })
        .then(res => {
            const msg = res.body?.messages?.flat().find((item: any) => item?.author?.id === userId);
            if (!msg?.id) {
                if (replyToChannel) messages.sendBotMessage(replyToChannel, `No recent messages found for user ${userId}.`);
                else native.showToast?.(`No recent messages found for user ${userId}.`, "info");
                return;
            }
            const url = buildLink(resolvedGuildId, String(msg.channel_id || channelId || ""), String(msg.id));
            if (replyToChannel) messages.sendBotMessage(replyToChannel, `Last active message by ${userId}: ${url}`);
            else native.openExternal?.(url.replace("https://discord.com", "discord://-"));
        })
        .catch(() => {
            if (replyToChannel) messages.sendBotMessage(replyToChannel, `Could not search last active message for ${userId}.`);
            else native.showToast?.(`Could not search last active message for ${userId}.`, "danger");
        });
}

definePlugin({
    name: "LastActive",
    description: "A plugin to jump to last active message from yourself or another user in a channel/server.",
    tags: ["Chat", "Utility"],
    authors: [{ name: "Crxa", id: "711604934201704469" }],

    start() {
        cleanups.push(
            ui.contextMenus.add("user-context", {
                icon: "icons/UserClock.svg",
                id: "vc-last-active-user",
                label: "Jump to Last Active Message",
                onClick(event) {
                    const userId = event.userId || "";
                    findLastActive(userId, event.channelId, event.guildId);
                },
            }),
            ui.contextMenus.add("channel-context", {
                icon: "icons/UserClock.svg",
                id: "vc-last-active-channel",
                label: "Jump to My Last Message",
                onClick(event) {
                    const userId = stores.me()?.id || "";
                    findLastActive(userId, event.channelId, event.guildId);
                },
            }),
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
                findLastActive(userId, ctx.channelId, undefined, ctx.channelId);
                return { cancel: true };
            },
        },
    ],
});
