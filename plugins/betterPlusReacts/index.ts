const { definePlugin, RestAPI, native } = equicord;

const MAX_HISTORY = 25;
const recentByChannel = new Map<string, string[]>(); // channelId -> message IDs (newest last)

const PLUS_CUSTOM_RE = /^(\++)<a?:([a-zA-Z0-9_]+):(\d+)>$/;
const PLUS_UNICODE_RE = /^(\++)(\p{Extended_Pictographic}(?:\uFE0F|\u200D\p{Extended_Pictographic})*)$/u;

definePlugin({
    name: "BetterPlusReacts",
    description: "The amount of plus before :emoji: is the message to add it to",
    authors: [{ name: "Joona", id: "297410829589020673" }],
    tags: ["Chat", "Emotes"],

    stop() {
        recentByChannel.clear();
    },

    gateway: {
        MESSAGE_CREATE(msg: { channel_id?: string; id?: string }) {
            if (typeof msg?.channel_id !== "string" || typeof msg?.id !== "string") return;
            let list = recentByChannel.get(msg.channel_id);
            if (!list) {
                list = [];
                recentByChannel.set(msg.channel_id, list);
            }
            list.push(msg.id);
            if (list.length > MAX_HISTORY) list.shift();
        },
    },

    onBeforeMessageSend(channelId, message) {
        const raw = message.content?.trim();
        if (!raw || !raw.startsWith("+")) return;

        let count = 0;
        let encodedEmoji = "";

        const cm = raw.match(PLUS_CUSTOM_RE);
        if (cm) {
            count = cm[1].length;
            encodedEmoji = encodeURIComponent(`${cm[2]}:${cm[3]}`);
        } else {
            const um = raw.match(PLUS_UNICODE_RE);
            if (!um) return;
            count = um[1].length;
            encodedEmoji = encodeURIComponent(um[2]);
        }

        const list = recentByChannel.get(channelId);
        if (!list || list.length < count) {
            native.showToast?.("BetterPlusReacts: not enough cached messages in this channel.");
            return { cancel: true };
        }
        const targetId = list[list.length - count];
        RestAPI.put({
            url: `/channels/${channelId}/messages/${targetId}/reactions/${encodedEmoji}/@me`,
        }).catch(() => {});
        return { cancel: true };
    },
});
