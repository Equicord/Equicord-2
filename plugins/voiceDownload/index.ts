import { getContextMessage } from "../viewRaw/messageContext";

const { definePlugin, ui, stores, messages, native } = equicord;

function voiceAttachment(message?: Record<string, any>): Record<string, any> | undefined {
    if (!Array.isArray(message?.attachments)) return;
    const isVoiceMessage = (Number(message.flags) & (1 << 13)) !== 0;
    return message.attachments.find((attachment: Record<string, any>) => {
        const ogg = /^audio\/ogg\b/i.test(attachment?.content_type ?? "")
            || /\.ogg$/i.test(attachment?.filename ?? "");
        return ogg || (isVoiceMessage && String(attachment?.content_type ?? "").startsWith("audio/"));
    });
}

let removePopover: (() => void) | null = null;

definePlugin({
    name: "VoiceDownload",
    description: "Adds a download to voice messages. (Opens a new browser tab)",
    tags: ["Voice", "Media"],
    authors: [{ name: "puv", id: "469441552251355137" }],

    start() {
        removePopover = ui.messagePopover.add("voice-download", {
            icon: "icons/Download.svg",
            tooltip: "Download Voice Message",
            label: "Voice DL",
            async onClick(event) {
                const msg = await getContextMessage(event);
                const att = voiceAttachment(msg);
                if (!att?.url) {
                    native.showToast?.("VoiceDownload: no voice attachment on message", "info");
                    return;
                }
                if (typeof att.url === "string" && att.url.startsWith("https://")) {
                    native.openExternal?.(att.url);
                    if (native.copyToClipboard?.(att.url)) {
                        native.showToast?.("Copied voice message audio URL", "success");
                    }
                }
            },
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
                    : stores.messages(ctx.channelId, 30).reverse().find(m => Boolean(voiceAttachment(m)));
                const att = voiceAttachment(msg);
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
