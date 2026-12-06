const { OptionType, definePlugin, definePluginSettings, storage } = equicord;

const STORAGE_KEY = "timings";
const pendingFetches = new Map<string, number>();

const settings = definePluginSettings({
    showIcon: {
        type: OptionType.BOOLEAN,
        description: "Show fetch time icon in message bar",
        default: true,
    },
    showMs: {
        type: OptionType.BOOLEAN,
        description: "Show milliseconds in timing",
        default: true,
    },
    iconColor: {
        type: OptionType.STRING,
        description: "Icon color (CSS color value)",
        default: "#00d166",
    },
});

function recordTiming(channelId: string, ms: number): void {
    const raw = storage.get<unknown>(STORAGE_KEY, {});
    const map = raw && typeof raw === "object" && !Array.isArray(raw) ? { ...(raw as Record<string, number>) } : {};
    map[channelId] = Math.max(0, Math.round(ms));
    const keys = Object.keys(map);
    if (keys.length > 100) delete map[keys[0]];
    storage.set(STORAGE_KEY, map as Equicord.Json);
}

definePlugin({
    name: "MessageFetchTimer",
    description: "Shows how long it took to fetch messages for the current channel",
    authors: [{ name: "GroupXyz", id: "950033410229944331" }],
    tags: ["Chat", "Utility"],
    settings,

    stop() {
        pendingFetches.clear();
    },

    onBeforeRestRequest(req) {
        if (req.method !== "GET") return;
        const m = req.url.match(/^\/channels\/(\d+)\/messages(?:\?|$)/);
        if (m) {
            pendingFetches.set(m[1], Date.now());
        }
    },

    gateway: {
        MESSAGE_CREATE(msg: { channel_id?: string }) {
            if (typeof msg?.channel_id !== "string") return;
            const started = pendingFetches.get(msg.channel_id);
            if (started !== undefined) {
                pendingFetches.delete(msg.channel_id);
                recordTiming(msg.channel_id, Date.now() - started);
            }
        },
    },
});
