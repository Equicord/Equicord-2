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

    // Fast path: check cached messages in the target channel
    if (channelId) {
        const recent = stores.messages(channelId, 100);
        for (let i = recent.length - 1; i >= 0; i--) {
            if (recent[i]?.author?.id === userId && recent[i]?.id) {
                const url = buildLink(resolvedGuildId, channelId, String(recent[i].id));
                native.copyToClipboard?.(url);
                if (replyToChannel) messages.sendBotMessage(replyToChannel, `Last active message by ${userId}: ${url}`);
                else native.showToast?.(`Copied last active message link: ${url}`, "success");
                return;
            }
        }
    }

    // Fallback: Discord search REST endpoint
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
        query: { author_id: userId, sort_by: "timestamp", sort_order: "desc" },
    })
        .then(res => {
            const msg = res.body?.messages?.[0]?.[0];
            if (!msg?.id) {
                if (replyToChannel) messages.sendBotMessage(replyToChannel, `No recent messages found for user ${userId}.`);
                else native.showToast?.(`No recent messages found for user ${userId}.`, "info");
                return;
            }
            const url = buildLink(resolvedGuildId, String(msg.channel_id || channelId || ""), String(msg.id));
            native.copyToClipboard?.(url);
            if (replyToChannel) messages.sendBotMessage(replyToChannel, `Last active message by ${userId}: ${url}`);
            else native.showToast?.(`Copied last active message link: ${url}`, "success");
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
                id: "vc-last-active-user",
                label: "Jump to Last Active Message",
                onClick(event) {
                    const userId = event.userId || stores.me()?.id || "";
                    findLastActive(userId, event.channelId, event.guildId);
                },
            }),
            ui.contextMenus.add("channel-context", {
                id: "vc-last-active-channel",
                label: "Jump to My Last Message",
                onClick(event) {
                    const userId = stores.me()?.id || event.userId || "";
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
