const { OptionType, definePlugin, definePluginSettings, storage, stores, ui, messages, RestAPI, native } = equicord;

interface ScheduledItem {
    id: string;
    channelId: string;
    content: string;
    sendAt: number;
    createdAt?: number;
}

const STORAGE_KEY = "scheduledQueue";
const DISCORD_EPOCH = 1420070400000n;

let timerId: number | null = null;
let isProcessing = false;
let scheduleMode = false;
const sentTimestamps = new Map<string, number[]>();
const cleanups: (() => void)[] = [];

function createNonce(): string {
    const ms = BigInt(Date.now()) - DISCORD_EPOCH;
    return String((ms > 0n ? ms : 0n) << 22n);
}

function loadQueue(): ScheduledItem[] {
    const raw = storage.get<unknown>(STORAGE_KEY, []);
    if (!Array.isArray(raw)) return [];
    return raw.filter(
        (x): x is ScheduledItem =>
            Boolean(x && typeof x.id === "string" && typeof x.channelId === "string" && typeof x.content === "string" && typeof x.sendAt === "number"),
    );
}

function saveQueue(items: ScheduledItem[]): void {
    items.sort((a, b) => a.sendAt - b.sendAt);
    storage.set(STORAGE_KEY, items as unknown as Equicord.Json);
}

function getChannelLabel(channelId: string): string {
    const ch = stores.channel(channelId);
    if (ch?.name) return `#${ch.name}`;
    return `#${channelId}`;
}

function parseScheduleTime(spec: string): number | null {
    const trimmed = spec.trim();
    // Compound or single relative delay: 30s, 10m, 1h30m, 2d
    const compoundRe = /^(?:(\d+(?:\.\d+)?)d)?(?:(\d+(?:\.\d+)?)h)?(?:(\d+(?:\.\d+)?)m)?(?:(\d+(?:\.\d+)?)s)?$/i;
    const rel = trimmed.match(compoundRe);
    if (rel && (rel[1] || rel[2] || rel[3] || rel[4])) {
        const ms = (Number(rel[1] || 0) * 86_400_000)
            + (Number(rel[2] || 0) * 3_600_000)
            + (Number(rel[3] || 0) * 60_000)
            + (Number(rel[4] || 0) * 1_000);
        if (Number.isFinite(ms) && ms > 0) return Date.now() + Math.round(ms);
    }

    // Time of day HH:MM (today, or tomorrow if already passed)
    const hhmm = trimmed.match(/^(\d{1,2}):(\d{2})$/);
    if (hhmm) {
        const h = Number(hhmm[1]);
        const m = Number(hhmm[2]);
        if (h >= 0 && h <= 23 && m >= 0 && m <= 59) {
            const target = new Date();
            target.setHours(h, m, 0, 0);
            if (target.getTime() <= Date.now()) target.setDate(target.getDate() + 1);
            return target.getTime();
        }
    }

    // ISO timestamp
    const parsed = Date.parse(trimmed);
    if (Number.isFinite(parsed) && parsed > Date.now()) return parsed;

    return null;
}

function scheduleMessage(channelId: string, content: string, sendAt: number): { ok: boolean; error?: string; item?: ScheduledItem; } {
    const maxPerMin = Math.max(1, Number(settings.store.maxMessagesPerMinute) || 3);
    const minuteStart = Math.floor(sendAt / 60_000) * 60_000;
    const queue = loadQueue();
    const bucketCount = queue.filter(
        m => m.channelId === channelId && m.sendAt >= minuteStart && m.sendAt < minuteStart + 60_000,
    ).length;
    if (bucketCount >= maxPerMin) {
        return { ok: false, error: `Maximum of ${maxPerMin} messages per channel per minute reached.` };
    }

    const item: ScheduledItem = {
        id: `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 6)}`,
        channelId,
        content: content.trim(),
        sendAt,
        createdAt: Date.now(),
    };
    queue.push(item);
    saveQueue(queue);
    return { ok: true, item };
}

async function sendItem(item: ScheduledItem): Promise<boolean> {
    try {
        await RestAPI.post({
            url: `/channels/${item.channelId}/messages`,
            body: { content: item.content, nonce: createNonce() },
        });
        if (settings.store.showNotifications) {
            native.showToast?.(
                `Scheduled message sent to ${getChannelLabel(item.channelId)}: ${item.content.slice(0, 60)}`,
                "success",
            );
        }
        return true;
    } catch {
        if (settings.store.showNotifications) {
            native.showToast?.(`Failed to send scheduled message to ${getChannelLabel(item.channelId)}`, "danger");
        }
        return false;
    }
}

async function checkDueMessages(): Promise<void> {
    if (isProcessing) return;
    isProcessing = true;
    try {
        const now = Date.now();
        const queue = loadQueue();
        if (queue.length === 0) return;

        const maxPerMin = Math.max(1, Number(settings.store.maxMessagesPerMinute) || 3);
        const remaining: ScheduledItem[] = [];
        const due: ScheduledItem[] = [];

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
            due.push(item);
        }

        if (due.length > 0) {
            saveQueue(remaining);
            for (const item of due) {
                await sendItem(item);
            }
        }
    } finally {
        isProcessing = false;
    }
}

function restartScheduler(): void {
    if (timerId !== null) {
        clearInterval(timerId);
        timerId = null;
    }
    const sec = Math.max(5, Number(settings.store.checkIntervalSeconds) || 10);
    timerId = setInterval(() => { void checkDueMessages(); }, sec * 1000);
}

function openViewScheduledModal(): void {
    const queue = loadQueue();
    if (!queue.length) {
        ui.modals.alert(
            "Scheduled Messages",
            "No scheduled messages pending.\n\nSchedule one with /schedule <delay|HH:MM> <message> or toggle the Calendar button in the chat bar.",
        );
        return;
    }
    const lines = queue.map(item =>
        `• [${item.id}] ${getChannelLabel(item.channelId)} @ ${new Date(item.sendAt).toLocaleString()}\n  ${item.content.slice(0, 120)}`,
    );
    ui.modals.confirm({
        title: `Scheduled Messages (${queue.length})`,
        body: [
            lines.join("\n\n"),
            "Commands: /schedule sendnow <id> · /schedule cancel <id> · /schedule clear",
        ].join("\n\n"),
        confirmText: "Clear All",
        onConfirm() {
            saveQueue([]);
            native.showToast?.("Cleared all scheduled messages.", "info");
        },
    });
}

function updateChatButton() {
    ui.chatButtons.update("scheduled-messages-toggle", {
        active: scheduleMode,
        color: scheduleMode ? "brand" : "default",
        tooltip: scheduleMode
            ? "Schedule Mode ON (next message schedules in 5m; click to turn off)"
            : "Schedule Message (toggle schedule mode)",
    });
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
    description: "Schedule messages to be sent at a specific time or after a delay.",
    authors: [
        { name: "mmeta", id: "297075664530440192" },
        { name: "prism", id: "390884143749136386" },
    ],
    tags: ["Chat", "Utility"],
    settings,

    start() {
        cleanups.push(
            ui.chatButtons.add("scheduled-messages-toggle", {
                icon: "icons/Calendar.svg",
                label: "Schedule Message",
                tooltip: "Schedule Message (toggle schedule mode)",
                active: scheduleMode,
                color: scheduleMode ? "brand" : "default",
                onClick() {
                    scheduleMode = !scheduleMode;
                    updateChatButton();
                    native.showToast?.(
                        scheduleMode
                            ? "Schedule Mode ON: send a message to schedule it (5m default), or use /schedule <delay|HH:MM> <msg>."
                            : "Schedule Mode OFF.",
                        "info",
                    );
                },
            }),
            ui.headerBar.add("scheduled-messages-view", {
                icon: "icons/PaperClock.svg",
                label: "View Scheduled Messages",
                tooltip: "View Scheduled Messages",
                onClick: openViewScheduledModal,
            }),
        );
        void checkDueMessages();
        restartScheduler();
    },

    stop() {
        if (timerId !== null) {
            clearInterval(timerId);
            timerId = null;
        }
        scheduleMode = false;
        sentTimestamps.clear();
        while (cleanups.length) cleanups.pop()?.();
    },

    onBeforeMessageSend(channelId, message) {
        if (!scheduleMode) return;
        const content = message.content?.trim();
        if (!content || content.startsWith("/")) return;
        scheduleMode = false;
        updateChatButton();

        const sendAt = Date.now() + 5 * 60_000;
        const res = scheduleMessage(channelId, content, sendAt);
        if (!res.ok) {
            native.showToast?.(res.error || "Could not schedule message.", "danger");
            return { cancel: true };
        }
        if (settings.store.showNotifications) {
            native.showToast?.(
                `Scheduled message [${res.item!.id}] for ${new Date(sendAt).toLocaleTimeString()} (5m).`,
                "success",
            );
        }
        return { cancel: true };
    },

    commands: [
        {
            name: "schedule",
            description: "Schedule a message or manage scheduled messages",
            usage: "/schedule <delay|HH:MM> <message> | /schedule list | /schedule sendnow <id> | /schedule cancel <id> | /schedule clear",
            execute(ctx) {
                const sub = (ctx.args[0] || "").trim();
                const subLower = sub.toLowerCase();

                if (!sub || subLower === "list") {
                    openViewScheduledModal();
                    const queue = loadQueue();
                    messages.sendBotMessage(
                        ctx.channelId,
                        queue.length === 0
                            ? "No scheduled messages pending."
                            : queue.map(m => `[${m.id}] ${getChannelLabel(m.channelId)} @ ${new Date(m.sendAt).toLocaleTimeString()}: ${m.content}`).join("\n"),
                    );
                    return { cancel: true };
                }

                if (subLower === "clear") {
                    saveQueue([]);
                    native.showToast?.("Cleared all scheduled messages.", "info");
                    return { cancel: true };
                }

                if (subLower === "cancel" || subLower === "remove") {
                    const id = (ctx.args[1] || "").trim();
                    const queue = loadQueue();
                    const next = queue.filter(m => m.id !== id);
                    if (next.length === queue.length) {
                        messages.sendBotMessage(ctx.channelId, `Scheduled message "${id}" not found.`);
                    } else {
                        saveQueue(next);
                        native.showToast?.(`Canceled scheduled message ${id}.`, "info");
                    }
                    return { cancel: true };
                }

                if (subLower === "sendnow") {
                    const id = (ctx.args[1] || "").trim();
                    const queue = loadQueue();
                    const target = queue.find(m => m.id === id);
                    if (!target) {
                        messages.sendBotMessage(ctx.channelId, `Scheduled message "${id}" not found.`);
                        return { cancel: true };
                    }
                    saveQueue(queue.filter(m => m.id !== id));
                    void sendItem(target);
                    return { cancel: true };
                }

                const text = ctx.rawArgs.trim().slice(sub.length).trim();
                const sendAt = parseScheduleTime(sub);
                if (sendAt === null || !text) {
                    native.showToast?.("Invalid delay/time. Use e.g. /schedule 10m hello or /schedule 14:30 meeting!", "warning");
                    return { cancel: true };
                }

                const res = scheduleMessage(ctx.channelId, text, sendAt);
                if (!res.ok) {
                    native.showToast?.(res.error || "Could not schedule message.", "danger");
                    return { cancel: true };
                }
                if (settings.store.showNotifications) {
                    native.showToast?.(`Scheduled message [${res.item!.id}] for ${new Date(sendAt).toLocaleString()}.`, "success");
                }
                return { cancel: true };
            },
        },
    ],
});
