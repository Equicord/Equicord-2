const { definePlugin, ui, stores, messages, native } = equicord;

let removePopover: (() => void) | null = null;

definePlugin({
    name: "VoiceDownload",
    description: "Adds a download to voice messages. (Opens a new browser tab)",
    tags: ["Voice", "Media"],
    authors: [{ name: "puv", id: "469441552251355137" }],

    start() {
        removePopover = ui.messagePopover.add("voice-download", {
            label: "Download Voice Message",
        });
    },

    stop() {
        removePopover?.();
        removePopover = null;
    },

    commands: [
        {
            name: "voicedl",
            description: "Copy/open the download URL for a voice message attachment",
            usage: "/voicedl [messageId]",
            execute(ctx) {
                const msgId = ctx.args[0];
                const msg = msgId
                    ? stores.message(ctx.channelId, msgId)
                    : stores.messages(ctx.channelId, 30).reverse().find(m =>
                        Array.isArray(m?.attachments) && m.attachments.some((a: any) => String(a?.content_type ?? "").startsWith("audio/")));
                const att = Array.isArray(msg?.attachments)
                    ? msg.attachments.find((a: any) => String(a?.content_type ?? "").startsWith("audio/"))
                    : undefined;
                if (!att?.url) {
                    messages.sendBotMessage(ctx.channelId, "VoiceDownload: no voice message found in this channel.");
                    return { cancel: true };
                }
                native.copyToClipboard?.(String(att.url));
                messages.sendBotMessage(ctx.channelId, `Voice message URL copied: ${att.url}`);
                return { cancel: true };
            },
        },
    ],
});
