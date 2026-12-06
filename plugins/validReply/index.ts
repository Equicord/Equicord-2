const { definePlugin, RestAPI } = equicord;

const msgCache = new Map<string, Record<string, any>>();
const inFlight = new Set<string>();

function rememberMessage(msg: Record<string, any>): void {
    if (typeof msg?.channel_id !== "string" || typeof msg?.id !== "string") return;
    const key = `${msg.channel_id}:${msg.id}`;
    if (msgCache.size >= 1500) {
        const oldest = msgCache.keys().next().value;
        if (oldest !== undefined) msgCache.delete(oldest);
    }
    msgCache.set(key, msg);
}

function prefetchReply(channelId: string, messageId: string): void {
    const key = `${channelId}:${messageId}`;
    if (msgCache.has(key) || inFlight.has(key)) return;
    inFlight.add(key);
    RestAPI.get<any>({ url: `/channels/${channelId}/messages?limit=1&around=${messageId}` })
        .then(res => {
            const list = Array.isArray(res.body) ? res.body : [];
            const found = list.find((m: any) => m?.id === messageId);
            if (found) rememberMessage(found);
        })
        .catch(() => {})
        .finally(() => inFlight.delete(key));
}

function hydrateReply(msg: Record<string, any>): boolean {
    if (!msg?.message_reference?.message_id || msg.referenced_message) return false;
    const chId = String(msg.message_reference.channel_id ?? msg.channel_id ?? "");
    const refId = String(msg.message_reference.message_id);
    if (!chId || !refId) return false;
    const cached = msgCache.get(`${chId}:${refId}`);
    if (cached) {
        msg.referenced_message = cached;
        return true;
    }
    prefetchReply(chId, refId);
    return false;
}

definePlugin({
    name: "ValidReply",
    description: 'Fixes "Message could not be loaded" upon hovering over the reply',
    authors: [{ name: "newwares", id: "421405303951851520" }],
    tags: ["Chat", "Utility"],

    stop() {
        msgCache.clear();
        inFlight.clear();
    },

    gatewayBefore: {
        MESSAGE_CREATE(msg: Record<string, any>) {
            rememberMessage(msg);
            if (hydrateReply(msg)) return msg;
        },
        MESSAGE_UPDATE(msg: Record<string, any>) {
            if (hydrateReply(msg)) return msg;
        },
    },
});
