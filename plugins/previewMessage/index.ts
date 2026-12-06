const { definePlugin, ui, messages } = equicord;

let removeBtn: (() => void) | null = null;

definePlugin({
    name: "PreviewMessage",
    description: "Lets you preview your message before sending it.",
    tags: ["Chat", "Utility"],
    authors: [{ name: "Syncxv", id: "549244932213309442" }],

    start() {
        removeBtn = ui.chatButtons.add("preview-message", {
            label: "Preview",
            tooltip: "Preview message draft",
            onClick() {
                ui.modals.alert(
                    "Preview Message",
                    "Use /preview <message> in chat to render a local preview without sending it to the channel.",
                );
            },
        });
    },

    stop() {
        removeBtn?.();
        removeBtn = null;
    },

    commands: [
        {
            name: "preview",
            description: "Preview a draft message locally without sending it to the channel",
            usage: "/preview <message>",
            execute(ctx) {
                const draft = ctx.rawArgs.trim();
                if (!draft) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /preview <message>");
                    return { cancel: true };
                }
                messages.sendBotMessage(ctx.channelId, {
                    title: "Message Preview",
                    content: draft,
                });
                return { cancel: true };
            },
        },
    ],
});
