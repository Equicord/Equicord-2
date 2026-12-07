import { getContextMessage } from "../viewRaw/messageContext";

const { definePlugin, ui, stores, messages, native } = equicord;

const DISCORD_EPOCH = 1420070400000n;

function snowflakeToDate(id: string): Date | null {
    if (!/^\d{17,20}$/.test(id)) return null;
    const ms = Number((BigInt(id) >> 22n) + DISCORD_EPOCH);
    return new Date(ms);
}

function isSameDay(a: Date, b: Date): boolean {
    return a.getFullYear() === b.getFullYear()
        && a.getMonth() === b.getMonth()
        && a.getDate() === b.getDate();
}

function formatReplyTimestamp(refDate: Date, baseDate: Date | null): string {
    if (baseDate && isSameDay(refDate, baseDate)) {
        return refDate.toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
    }
    return refDate.toLocaleString();
}

let removeDeco: (() => void) | null = null;

definePlugin({
    name: "ReplyTimestamp",
    description: "Shows a timestamp on replied-message previews",
    tags: ["Chat", "Appearance"],
    authors: [{ name: "Kyuuhachi", id: "236588665420251137" }],

    start() {
        removeDeco = ui.messageDecorations.add("reply-timestamp", {
            icon: "icons/Clock.svg",
            label: "Reply Timestamp",
            tooltip: "Show timestamp of replied message",
            async onClick(event) {
                const msg = await getContextMessage(event);
                const refMsg = msg?.referenced_message;
                const refId = refMsg?.id
                    ? String(refMsg.id)
                    : msg?.message_reference?.message_id
                        ? String(msg.message_reference.message_id)
                        : "";
                const refDate = refMsg?.timestamp
                    ? new Date(refMsg.timestamp)
                    : refId
                        ? snowflakeToDate(refId)
                        : null;
                if (!refDate || Number.isNaN(refDate.getTime())) {
                    native.showToast?.("ReplyTimestamp: This message has no referenced message.", "warning");
                    return;
                }
                const baseDate = msg?.timestamp
                    ? new Date(msg.timestamp)
                    : msg?.id
                        ? snowflakeToDate(String(msg.id))
                        : null;
                const display = formatReplyTimestamp(refDate, baseDate);
                const unix = Math.floor(refDate.getTime() / 1000);
                const discordTag = `<t:${unix}:F>`;
                native.copyToClipboard?.(discordTag);
                ui.modals.alert(
                    "Replied Message Timestamp",
                    [
                        refId ? `Message ID: ${refId}` : "",
                        `Reply Preview: [${display}]`,
                        `Local: ${refDate.toLocaleString()}`,
                        `UTC: ${refDate.toISOString()}`,
                        `Discord tag (copied): ${discordTag}`,
                    ].filter(Boolean).join("\n"),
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
                const refId = msg?.referenced_message?.id || msg?.message_reference?.message_id || msgId;
                const refDate = msg?.referenced_message?.timestamp
                    ? new Date(msg.referenced_message.timestamp)
                    : refId
                        ? snowflakeToDate(String(refId))
                        : null;
                if (!refDate || Number.isNaN(refDate.getTime())) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /replytime <snowflakeId>");
                    return { cancel: true };
                }
                const baseDate = msg?.timestamp ? new Date(msg.timestamp) : null;
                const unix = Math.floor(refDate.getTime() / 1000);
                messages.sendBotMessage(
                    ctx.channelId,
                    `Message ${refId} timestamp: [${formatReplyTimestamp(refDate, baseDate)}] (${refDate.toISOString()} / <t:${unix}:F>)`,
                );
                return { cancel: true };
            },
        },
    ],
});
