const { definePlugin, stores, messages, native } = equicord;

const IS_VOICE_MESSAGE = 1 << 13;
let lastVoiceUrl: string | null = null;

function findVoiceUrl(msg: Record<string, any> | undefined): string | null {
    if (!msg || !Array.isArray(msg.attachments)) return null;
    const att = msg.attachments.find((a: any) =>
        String(a?.content_type ?? "").startsWith("audio/") ||
        Boolean(a?.waveform) ||
        (Number(msg.flags ?? 0) & IS_VOICE_MESSAGE) !== 0);
    return typeof att?.url === "string" ? att.url : null;
}

definePlugin({
    name: "VoiceMessagesInBackground",
    description: "Keeps voice messages playing across chats with a synchronized mini player.",
    tags: ["Voice", "Media", "Chat"],
    authors: [{ name: "ELJoOker", id: "605894319408283678" }],

    stop() {
        lastVoiceUrl = null;
    },

    gateway: {
        MESSAGE_CREATE(data: Record<string, any>) {
            const url = findVoiceUrl(data);
            if (url) lastVoiceUrl = url;
        },
    },

    commands: [
        {
            name: "playvoice",
            description: "Play a voice message attachment in the background",
            usage: "/playvoice [messageId]",
            execute(ctx) {
                const msgId = ctx.args[0];
                const msg = msgId ? stores.message(ctx.channelId, msgId) : undefined;
                const url = findVoiceUrl(msg) || lastVoiceUrl;
                if (!url) {
                    messages.sendBotMessage(ctx.channelId, "No voice message attachment found to play.");
                    return { cancel: true };
                }
                native.playAudio?.(url, 1.0);
                messages.sendBotMessage(ctx.channelId, `Playing voice message in background: ${url}`);
                return { cancel: true };
            },
        },
    ],
});
