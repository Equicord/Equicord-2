const { OptionType, definePlugin, definePluginSettings, storage, ui, RestAPI, native } = equicord;

const STORAGE_KEY = "timings";
const pendingFetches = new Map<string, number>();
const channelTimings = new Map<string, { time: number; timestamp: number }>();

let currentChannelId: string | null = null;
let removeChatButton: (() => void) | null = null;

function formatTimeAgo(timestampMs: number): string {
    const diff = Math.max(0, Date.now() - timestampMs);
    const seconds = Math.floor(diff / 1000);
    const minutes = Math.floor(seconds / 60);
    const hours = Math.floor(minutes / 60);
    const days = Math.floor(hours / 24);

    if (days > 0) return `${days} day${days > 1 ? "s" : ""} ago`;
    if (hours > 0) return `${hours} hour${hours > 1 ? "s" : ""} ago`;
    if (minutes > 0) return `${minutes} minute${minutes > 1 ? "s" : ""} ago`;
    return "just now";
}

function formatDisplayTime(ms: number): string | null {
    if (settings.store.showMs) return `${Math.round(ms)}ms`;
    const secs = Math.round(ms / 1000);
    return secs === 0 ? null : `${secs}s`;
}

function recordTiming(channelId: string, ms: number): void {
    const rounded = Math.max(0, Math.round(ms));
    channelTimings.set(channelId, { time: rounded, timestamp: Date.now() });

    const raw = storage.get<unknown>(STORAGE_KEY, {});
    const map = raw && typeof raw === "object" && !Array.isArray(raw) ? { ...(raw as Record<string, number>) } : {};
    map[channelId] = rounded;
    const keys = Object.keys(map);
    if (keys.length > 100) delete map[keys[0]];
    storage.set(STORAGE_KEY, map as Equicord.Json);

    refreshChatButton();
}

function refreshChatButton(): void {
    if (!removeChatButton) return;
    const entry = currentChannelId ? channelTimings.get(currentChannelId) : undefined;
    if (!entry) {
        ui.chatButtons.update("message-fetch-timer", {
            icon: "icons/Clock.svg",
            label: "Fetch Time",
            tooltip: "Measure message fetch latency for this channel",
            showLabel: false,
            color: settings.store.iconColor || "default",
        });
        return;
    }

    const displayTime = formatDisplayTime(entry.time);
    const timeAgo = formatTimeAgo(entry.timestamp);
    ui.chatButtons.update("message-fetch-timer", {
        icon: "icons/Clock.svg",
        label: displayTime ?? `${entry.time}ms`,
        showLabel: Boolean(displayTime),
        tooltip: `Messages loaded in ${entry.time}ms (${timeAgo})`,
        color: settings.store.iconColor || "positive",
    });
}

function syncChatButton(): void {
    if (settings.store.showIcon && !removeChatButton) {
        removeChatButton = ui.chatButtons.add("message-fetch-timer", {
            icon: "icons/Clock.svg",
            label: "Fetch Time",
            tooltip: "Measure message fetch latency for this channel",
            color: settings.store.iconColor || "default",
            async onClick(event) {
                const channelId = event.channelId || currentChannelId;
                if (!channelId) {
                    native.showToast?.("Open a channel to check message fetch time.", "info");
                    return;
                }
                currentChannelId = channelId;
                const started = Date.now();
                try {
                    await RestAPI.get({ url: `/channels/${channelId}/messages`, query: { limit: 1 } });
                    const elapsed = Date.now() - started;
                    recordTiming(channelId, elapsed);
                    native.showToast?.(`Messages loaded in ${elapsed}ms (just now)`, "info");
                } catch {
                    const existing = channelTimings.get(channelId);
                    if (existing) {
                        native.showToast?.(`Last fetch: ${existing.time}ms (${formatTimeAgo(existing.timestamp)})`, "info");
                    } else {
                        native.showToast?.("Could not measure message fetch time for this channel.", "warning");
                    }
                }
            },
        });
        refreshChatButton();
    } else if (!settings.store.showIcon && removeChatButton) {
        removeChatButton();
        removeChatButton = null;
    }
}

const settings = definePluginSettings({
    showIcon: {
        type: OptionType.BOOLEAN,
        description: "Show fetch time icon in message bar",
        default: true,
        onChange: syncChatButton,
    },
    showMs: {
        type: OptionType.BOOLEAN,
        description: "Show milliseconds in timing",
        default: true,
        onChange: refreshChatButton,
    },
    iconColor: {
        type: OptionType.STRING,
        description: "Icon color (CSS color value)",
        default: "#00d166",
        onChange: refreshChatButton,
    },
});

definePlugin({
    name: "MessageFetchTimer",
    description: "Shows how long it took to fetch messages for the current channel",
    authors: [{ name: "GroupXyz", id: "950033410229944331" }],
    tags: ["Chat", "Utility"],
    settings,

    start() {
        syncChatButton();
    },

    stop() {
        removeChatButton?.();
        removeChatButton = null;
        pendingFetches.clear();
        channelTimings.clear();
        currentChannelId = null;
    },

    onBeforeRestRequest(req) {
        if (req.method !== "GET") return;
        const m = req.url.match(/^\/channels\/(\d+)\/messages(?:\?|$)/);
        if (m) {
            currentChannelId = m[1];
            if (!pendingFetches.has(m[1])) {
                pendingFetches.set(m[1], Date.now());
            }
            refreshChatButton();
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
