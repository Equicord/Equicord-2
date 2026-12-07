const { definePlugin, ui, stores, messages, native } = equicord;

const DISCORD_EPOCH = 1420070400000n;

function snowflakeToDate(id: string): Date | null {
    if (!/^\d{17,20}$/.test(id)) return null;
    const ms = Number((BigInt(id) >> 22n) + DISCORD_EPOCH);
    return new Date(ms);
}

let removeDeco: (() => void) | null = null;

definePlugin({
    name: "ReplyTimestamp",
    description: "Shows a timestamp on replied-message previews",
    tags: ["Chat", "Appearance"],
    authors: [{ name: "Kyuuhachi", id: "236588665420251137" }],

    start() {
        removeDeco = ui.messageDecorations.add("reply-timestamp", {
            label: "Reply Timestamp",
            onClick(event) {
                const msg = event.channelId && event.messageId
                    ? stores.message(event.channelId, event.messageId)
                    : undefined;
                const refId = msg?.message_reference?.message_id
                    ? String(msg.message_reference.message_id)
                    : event.messageId || "";
                const date = refId ? snowflakeToDate(refId) : null;
                if (!date) {
                    native.showToast?.("ReplyTimestamp: no valid message snowflake in context.", "warning");
                    return;
                }
                const unix = Math.floor(date.getTime() / 1000);
                const discordTag = `<t:${unix}:F>`;
                const isReply = Boolean(msg?.message_reference?.message_id);
                native.copyToClipboard?.(discordTag);
                ui.modals.alert(
                    isReply ? "Replied Message Timestamp" : "Message Timestamp",
                    `Message ID: ${refId}\nLocal: ${date.toLocaleString()}\nUTC: ${date.toISOString()}\nDiscord tag (copied): ${discordTag}`,
                );
            },
        });
    },

    stop() {
        removeDeco?.();
        removeDeco = null;
    },

    commands: [
        {
            name: "replytime",
            description: "Decode the timestamp of a message or the message it replied to",
            usage: "/replytime <messageId>",
            execute(ctx) {
                const msgId = (ctx.args[0] || "").trim();
                const msg = msgId ? stores.message(ctx.channelId, msgId) : undefined;
                const refId = msg?.message_reference?.message_id || msgId;
                const date = refId ? snowflakeToDate(String(refId)) : null;
                if (!date) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /replytime <snowflakeId>");
                    return { cancel: true };
                }
                messages.sendBotMessage(ctx.channelId, `Message ${refId} timestamp: ${date.toISOString()}`);
                return { cancel: true };
            },
        },
    ],
});
