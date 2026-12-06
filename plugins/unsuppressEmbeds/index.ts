const { definePlugin, RestAPI, native } = equicord;

const SUPPRESS_EMBEDS = 1 << 2;
const lastMessageInChannel = new Map<string, { id: string; flags: number }>();

definePlugin({
    name: "UnsuppressEmbeds",
    description: "Allows you to unsuppress embeds in messages",
    authors: [
        { name: "rad", id: "610945092504780823" },
        { name: "HypedDomi", id: "354191516979429376" },
    ],
    tags: ["Chat", "Utility"],

    stop() {
        lastMessageInChannel.clear();
    },

    gateway: {
        MESSAGE_CREATE(msg: { channel_id?: string; id?: string; flags?: number }) {
            if (typeof msg?.channel_id === "string" && typeof msg?.id === "string") {
                lastMessageInChannel.set(msg.channel_id, { id: msg.id, flags: Number(msg.flags) || 0 });
            }
        },
    },

    onBeforeMessageSend(channelId, message) {
        const m = message.content?.trim().match(/^\/(unsuppress|suppress)(?:\s+(\d+))?$/i);
        if (!m) return;
        const unsuppress = m[1].toLowerCase() === "unsuppress";
        const targetId = m[2] ?? lastMessageInChannel.get(channelId)?.id;
        if (!targetId) {
            native.showToast?.("UnsuppressEmbeds: provide a message ID.");
            return { cancel: true };
        }
        const curFlags = lastMessageInChannel.get(channelId)?.id === targetId
            ? lastMessageInChannel.get(channelId)!.flags
            : 0;
        const nextFlags = unsuppress ? curFlags & ~SUPPRESS_EMBEDS : curFlags | SUPPRESS_EMBEDS;
        RestAPI.patch({
            url: `/channels/${channelId}/messages/${targetId}`,
            body: { flags: nextFlags },
        })
            .then(() => native.showToast?.(unsuppress ? "Unsuppressed embeds." : "Suppressed embeds."))
            .catch(() => native.showToast?.("Failed to update message embeds."));
        return { cancel: true };
    },
});
