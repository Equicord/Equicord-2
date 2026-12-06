const { definePlugin, ui, stores, messages, RestAPI } = equicord;

const cleanups: (() => void)[] = [];

definePlugin({
    name: "RepeatMessages",
    description: "Allows you to repeat messages quickly. If you hold shift while clicking the Repeat option, it will reply to the message.",
    tags: ["Chat"],
    authors: [
        { name: "✨Tolgchu✨", id: "329671025312923648" },
        { name: "thororen", id: "848339671629299742" },
    ],

    start() {
        cleanups.push(
            ui.contextMenus.add("message", { id: "vc-repeat-message", label: "Repeat" }),
            ui.messagePopover.add("repeat-message", { label: "Repeat" }),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },

    commands: [
        {
            name: "repeat",
            description: "Re-send a cached message in this channel (add 'reply' to reply to it)",
            usage: "/repeat [messageId] [reply]",
            execute(ctx) {
                const msgId = ctx.args[0] && ctx.args[0] !== "reply" ? ctx.args[0] : "";
                const asReply = ctx.args.includes("reply");
                const target = msgId
                    ? stores.message(ctx.channelId, msgId)
                    : stores.messages(ctx.channelId, 1)[0];
                if (!target || typeof target.content !== "string" || !target.content.trim()) {
                    messages.sendBotMessage(ctx.channelId, "RepeatMessages: no cached text message found to repeat.");
                    return { cancel: true };
                }
                const body: Record<string, any> = { content: target.content };
                if (asReply && target.id) {
                    body.message_reference = { message_id: target.id, channel_id: ctx.channelId };
                }
                void RestAPI.post({ url: `/channels/${ctx.channelId}/messages`, body }).catch(() => {
                    messages.sendBotMessage(ctx.channelId, "RepeatMessages: failed to send repeated message.");
                });
                return { cancel: true };
            },
        },
    ],
});
