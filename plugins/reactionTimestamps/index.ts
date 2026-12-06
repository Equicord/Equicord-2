const { definePlugin, dataStore, messages, stores } = equicord;

const MAX_TIMESTAMPS = 2000;
const STORE_KEY = "reaction-timestamps";
const timestamps = new Map<string, number>();

function emojiKey(emoji: any): string {
    return `${emoji?.name ?? ""}:${emoji?.id ?? ""}`;
}

function makeKey(channelId: string, messageId: string, userId: string, emoji: any): string {
    return `${channelId}:${messageId}:${userId}:${emojiKey(emoji)}`;
}

function remember(channelId: string, messageId: string, userId: string, emoji: any): void {
    const key = makeKey(channelId, messageId, userId, emoji);
    timestamps.set(key, Date.now());
    if (timestamps.size > MAX_TIMESTAMPS) {
        const oldest = timestamps.keys().next().value;
        if (oldest) timestamps.delete(oldest);
    }
    void dataStore.set(STORE_KEY, Object.fromEntries(timestamps));
}

definePlugin({
    name: "ReactionTimestamps",
    description: "Shows each reaction time in the reaction popout.",
    authors: [{ name: "Kurt", id: "112222963276750848" }],
    tags: ["Reactions", "Chat"],

    async start() {
        const saved = await dataStore.get<Record<string, number>>(STORE_KEY);
        if (saved && typeof saved === "object") {
            for (const [k, v] of Object.entries(saved)) {
                if (typeof v === "number") timestamps.set(k, v);
            }
        }
    },

    stop() {
        timestamps.clear();
    },

    gateway: {
        MESSAGE_REACTION_ADD(data: Record<string, any>) {
            if (!data?.channel_id || !data?.message_id || !data?.user_id || !data?.emoji) return;
            remember(String(data.channel_id), String(data.message_id), String(data.user_id), data.emoji);
        },
        MESSAGE_REACTION_REMOVE(data: Record<string, any>) {
            if (!data?.channel_id || !data?.message_id || !data?.user_id || !data?.emoji) return;
            timestamps.delete(makeKey(String(data.channel_id), String(data.message_id), String(data.user_id), data.emoji));
            void dataStore.set(STORE_KEY, Object.fromEntries(timestamps));
        },
    },

    commands: [
        {
            name: "reactiontimes",
            description: "Show recorded reaction timestamps for a message",
            usage: "/reactiontimes <messageId>",
            execute(ctx) {
                const msgId = ctx.args[0];
                if (!msgId) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /reactiontimes <messageId>");
                    return { cancel: true };
                }
                const prefix = `${ctx.channelId}:${msgId}:`;
                const lines: string[] = [];
                for (const [key, ts] of timestamps.entries()) {
                    if (!key.startsWith(prefix)) continue;
                    const rest = key.slice(prefix.length);
                    const [userId, emojiName] = rest.split(":");
                    const user = stores.user(userId);
                    const who = user?.global_name || user?.username || userId;
                    lines.push(`${emojiName || "?"} by ${who} at ${new Date(ts).toISOString()}`);
                }
                messages.sendBotMessage(
                    ctx.channelId,
                    lines.length ? lines.join("\n") : `No reaction timestamps recorded for message ${msgId}.`,
                );
                return { cancel: true };
            },
        },
    ],
});
