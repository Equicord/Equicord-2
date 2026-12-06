const { OptionType, definePlugin, definePluginSettings, RestAPI } = equicord;

const settings = definePluginSettings({
    timePeriod: {
        type: OptionType.NUMBER,
        description: "The duration of bursts (in seconds).",
        default: 3,
    },
    shouldMergeWithAttachment: {
        type: OptionType.BOOLEAN,
        description: "Should the message be merged if the last message has an attachment?",
        default: false,
    },
    useSpace: {
        type: OptionType.BOOLEAN,
        description: "Whether to add a space between messages when merging instead of new lines.",
        default: false,
    },
});

interface LastMessage {
    id: string;
    authorId: string;
    content: string;
    hasAttachments: boolean;
    timestampMs: number;
}

interface ChannelMeta {
    isGroupDM: boolean;
    name?: string;
}

let selfId: string | null = null;
const lastByChannel = new Map<string, LastMessage>();
const channelMeta = new Map<string, ChannelMeta>();

function recordChannel(ch: Record<string, any>): void {
    if (!ch || typeof ch.id !== "string") return;
    channelMeta.set(ch.id, {
        isGroupDM: ch.type === 3,
        name: typeof ch.name === "string" ? ch.name : undefined,
    });
}

definePlugin({
    name: "MessageBurst",
    description: "Merges messages sent within a time period with your previous sent message if no one else sends a message before you.",
    authors: [{ name: "port", id: "1318383159645311009" }],
    tags: ["Chat"],
    settings,

    start() {
        lastByChannel.clear();
        channelMeta.clear();
    },

    stop() {
        lastByChannel.clear();
        channelMeta.clear();
        selfId = null;
    },

    gateway: {
        READY(data: { user?: { id?: string }; private_channels?: Record<string, any>[] }) {
            if (typeof data?.user?.id === "string") selfId = data.user.id;
            if (Array.isArray(data?.private_channels)) {
                for (const ch of data.private_channels) recordChannel(ch);
            }
        },
        CHANNEL_CREATE(ch: Record<string, any>) {
            recordChannel(ch);
        },
        CHANNEL_UPDATE(ch: Record<string, any>) {
            recordChannel(ch);
        },
        MESSAGE_CREATE(msg: Record<string, any>) {
            if (typeof msg?.channel_id !== "string" || typeof msg?.id !== "string" || typeof msg?.author?.id !== "string") {
                return;
            }
            const ts = typeof msg.timestamp === "string" ? Date.parse(msg.timestamp) : Date.now();
            lastByChannel.set(msg.channel_id, {
                id: msg.id,
                authorId: msg.author.id,
                content: typeof msg.content === "string" ? msg.content : "",
                hasAttachments: Array.isArray(msg.attachments) && msg.attachments.length > 0,
                timestampMs: Number.isFinite(ts) ? ts : Date.now(),
            });
        },
        MESSAGE_UPDATE(msg: Record<string, any>) {
            if (typeof msg?.channel_id !== "string" || typeof msg?.id !== "string") return;
            const last = lastByChannel.get(msg.channel_id);
            if (!last || last.id !== msg.id) return;
            if (typeof msg.content === "string") last.content = msg.content;
            if (Array.isArray(msg.attachments)) last.hasAttachments = msg.attachments.length > 0;
        },
        MESSAGE_DELETE(data: { channel_id?: string; id?: string }) {
            if (typeof data?.channel_id !== "string" || typeof data?.id !== "string") return;
            if (lastByChannel.get(data.channel_id)?.id === data.id) {
                lastByChannel.delete(data.channel_id);
            }
        },
    },

    onBeforeMessageSend(channelId, message) {
        if (!selfId || !message.content) return;
        const last = lastByChannel.get(channelId);
        if (!last || last.authorId !== selfId) return;

        const ch = channelMeta.get(channelId);
        if (ch?.isGroupDM && ch.name && ch.name === last.content) return;
        if (last.hasAttachments && !settings.store.shouldMergeWithAttachment) return;

        const windowMs = Math.max(0, Number(settings.store.timePeriod) || 0) * 1000;
        if (Date.now() - last.timestampMs > windowMs) return;

        const separator = settings.store.useSpace ? " " : "\n";
        const newContent = last.content + separator + message.content;
        if (newContent.length > 2000) return;

        last.content = newContent;
        last.timestampMs = Date.now();
        RestAPI.patch({
            url: `/channels/${channelId}/messages/${last.id}`,
            body: { content: newContent },
        }).catch(() => {});

        return { cancel: true };
    },
});
