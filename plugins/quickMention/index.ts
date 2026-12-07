const { definePlugin, ui, stores, messages, native } = equicord;

let removePopover: (() => void) | null = null;

definePlugin({
    name: "QuickMention",
    description: "Adds a quick mention button to the message actions bar",
    tags: ["Chat", "Shortcuts"],
    authors: [{ name: "kemo", id: "715746190813298788" }],

    start() {
        removePopover = ui.messagePopover.add("quick-mention", {
            label: "Mention",
            onClick(event) {
                const channelId = event.channelId || "";
                const msg = (channelId && event.messageId && stores.message(channelId, event.messageId))
                    || (channelId && stores.messages(channelId, 1)[0])
                    || undefined;
                const authorId = msg?.author?.id;
                if (!authorId) {
                    native.showToast?.("QuickMention: no message author cached", "warning");
                    return;
                }
                const mention = `<@${authorId}>`;
                native.copyToClipboard?.(mention);
                native.showToast?.(`Copied mention ${mention}`, "success");
            },
        });
    },

    stop() {
        removePopover?.();
        removePopover = null;
    },

    commands: [
        {
            name: "qmention",
            description: "Copy the mention for the author of a message (or latest message in this channel)",
            usage: "/qmention [messageId]",
            execute(ctx) {
                const msgId = ctx.args[0];
                const msg = msgId
                    ? stores.message(ctx.channelId, msgId)
                    : stores.messages(ctx.channelId, 1)[0];
                const authorId = msg?.author?.id;
                if (!authorId) {
                    messages.sendBotMessage(ctx.channelId, "QuickMention: no cached message author found.");
                    return { cancel: true };
                }
                const mention = `<@${authorId}>`;
                native.copyToClipboard?.(mention);
                messages.sendBotMessage(ctx.channelId, `Copied mention: ${mention}`);
                return { cancel: true };
            },
        },
    ],
});
