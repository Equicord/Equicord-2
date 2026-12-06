const { OptionType, definePlugin, definePluginSettings, storage, RestAPI, native } = equicord;

interface ScheduledItem {
    id: string;
    channelId: string;
    content: string;
    sendAt: number;
}

const STORAGE_KEY = "scheduledQueue";
let timerId: number | null = null;
const sentTimestamps = new Map<string, number[]>();

function loadQueue(): ScheduledItem[] {
    const raw = storage.get<unknown>(STORAGE_KEY, []);
    if (!Array.isArray(raw)) return [];
    return raw.filter(
        (x): x is ScheduledItem =>
            Boolean(x && typeof x.id === "string" && typeof x.channelId === "string" && typeof x.content === "string" && typeof x.sendAt === "number"),
    );
}

function saveQueue(items: ScheduledItem[]): void {
    storage.set(STORAGE_KEY, items as unknown as Equicord.Json);
}

function parseDelayMs(spec: string): number | null {
    const m = spec.trim().match(/^(\d+(?:\.\d+)?)(s|m|h|d)$/i);
    if (!m) return null;
    const val = Number(m[1]);
    if (!Number.isFinite(val) || val <= 0) return null;
    const unit = m[2].toLowerCase();
    const mult = unit === "s" ? 1000 : unit === "m" ? 60_000 : unit === "h" ? 3_600_000 : 86_400_000;
    return Math.round(val * mult);
}

function checkDueMessages(): void {
    const now = Date.now();
    const queue = loadQueue();
    if (queue.length === 0) return;

    const maxPerMin = Math.max(1, Number(settings.store.maxMessagesPerMinute) || 3);
    const remaining: ScheduledItem[] = [];
    let changed = false;

    for (const item of queue) {
        if (item.sendAt > now) {
            remaining.push(item);
            continue;
        }
        const recent = (sentTimestamps.get(item.channelId) ?? []).filter(t => now - t < 60_000);
        if (recent.length >= maxPerMin) {
            remaining.push(item);
            continue;
        }
        recent.push(now);
        sentTimestamps.set(item.channelId, recent);
        changed = true;
        RestAPI.post({ url: `/channels/${item.channelId}/messages`, body: { content: item.content } })
            .then(() => {
                if (settings.store.showNotifications) {
                    native.showToast?.(`Scheduled message sent: ${item.content.slice(0, 80)}`);
                }
            })
            .catch(() => {
                if (settings.store.showNotifications) {
                    native.showToast?.(`Failed to send scheduled message in #${item.channelId}`);
                }
            });
    }

    if (changed) saveQueue(remaining);
}

function restartScheduler(): void {
    if (timerId !== null) {
        clearInterval(timerId);
        timerId = null;
    }
    const sec = Math.max(5, Number(settings.store.checkIntervalSeconds) || 10);
    timerId = setInterval(checkDueMessages, sec * 1000);
}

const settings = definePluginSettings({
    maxMessagesPerMinute: {
        type: OptionType.SLIDER,
        description: "Max scheduled messages per channel that can fire in the same minute.",
        markers: [1, 2, 3, 4, 5],
        default: 3,
    },
    checkIntervalSeconds: {
        type: OptionType.SLIDER,
        description: "How often to check for messages to send (seconds).",
        markers: [5, 10, 15, 30, 60],
        default: 10,
        onChange: () => restartScheduler(),
    },
    showNotifications: {
        type: OptionType.BOOLEAN,
        description: "Show toast notifications when messages are sent.",
        default: true,
    },
    showPhantomMessages: {
        type: OptionType.BOOLEAN,
        description: "Show scheduled messages as phantom messages in chat.",
        default: true,
    },
});

definePlugin({
    name: "ScheduledMessages",
    description: "Schedule messages to be sent at a specific time or after a delay. Use /schedule <delay e.g. 10m> <message>.",
    authors: [
        { name: "mmeta", id: "297075664530440192" },
        { name: "prism", id: "390884143749136386" },
    ],
    tags: ["Chat", "Utility"],
    settings,

    start() {
        checkDueMessages();
        restartScheduler();
    },

    stop() {
        if (timerId !== null) {
            clearInterval(timerId);
            timerId = null;
        }
        sentTimestamps.clear();
    },

    onBeforeMessageSend(channelId, message) {
        const raw = message.content?.trim();
        if (!raw) return;

        if (raw === "/schedule list") {
            const queue = loadQueue();
            native.showToast?.(
                queue.length === 0
                    ? "No scheduled messages pending."
                    : `${queue.length} scheduled message(s) pending.`,
            );
            return { cancel: true };
        }
        if (raw === "/schedule clear") {
            saveQueue([]);
            native.showToast?.("Cleared all scheduled messages.");
            return { cancel: true };
        }

        const m = raw.match(/^\/schedule\s+(\S+)\s+([\s\S]+)$/i);
        if (!m) return;
        const delayMs = parseDelayMs(m[1]);
        if (delayMs === null) {
            native.showToast?.("Invalid delay. Use e.g. /schedule 30s hello or /schedule 10m meeting!");
            return { cancel: true };
        }

        const queue = loadQueue();
        queue.push({
            id: `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 6)}`,
            channelId,
            content: m[2].trim(),
            sendAt: Date.now() + delayMs,
        });
        saveQueue(queue);
        if (settings.store.showNotifications) {
            native.showToast?.(`Scheduled message for ${m[1]} from now.`);
        }
        return { cancel: true };
    },
});
