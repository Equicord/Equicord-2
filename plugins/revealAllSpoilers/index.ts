const { definePlugin, stores, messages } = equicord;

definePlugin({
    name: "RevealAllSpoilers",
    description: "Reveal all spoilers in a message by Ctrl-clicking a spoiler, or in the chat with Ctrl+Shift-click",
    tags: ["Accessibility", "Chat", "Shortcuts", "Utility"],
    authors: [{ name: "whqwert", id: "586239091520176128" }],

    commands: [
        {
            name: "unspoiler",
            description: "Reveal all ||spoiler|| blocks in a cached message locally",
            usage: "/unspoiler [messageId]",
            execute(ctx) {
                const msgId = ctx.args[0];
                const msg = msgId
                    ? stores.message(ctx.channelId, msgId)
                    : stores.messages(ctx.channelId, 30).reverse().find(m => typeof m?.content === "string" && m.content.includes("||"));
                if (!msg || typeof msg.content !== "string") {
                    messages.sendBotMessage(ctx.channelId, "RevealAllSpoilers: no message with spoilers found.");
                    return { cancel: true };
                }
                const revealed = msg.content.replace(/\|\|([\s\S]+?)\|\|/g, "$1");
                messages.updateMessage(ctx.channelId, String(msg.id), { content: revealed });
                messages.sendBotMessage(ctx.channelId, `Revealed spoilers: ${revealed}`);
                return { cancel: true };
            },
        },
    ],
});
