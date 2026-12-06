const { OptionType, definePlugin, definePluginSettings, RestAPI, native } = equicord;

type SplitMode = "characters" | "spaces" | "newlines";

const MESSAGE_LIMIT = 2000;
const NITRO_MESSAGE_LIMIT = 4000;
const SLOWMODE_BUFFER_MS = 250;
const VALID_MODES = new Set<SplitMode>(["characters", "spaces", "newlines"]);

const settings = definePluginSettings({
    sendDelay: {
        type: OptionType.SLIDER,
        description: "Minimum delay between each chunk in seconds.",
        markers: [0.5, 1, 1.5, 2, 2.5, 3, 4, 5, 6, 8, 10],
        default: 1,
    },
    splitMode: {
        type: OptionType.SELECT,
        description: "Prefer this boundary when splitting a message.",
        options: [
            { value: "newlines", label: "Newlines", default: true },
            { value: "spaces", label: "Spaces" },
            { value: "characters", label: "Strict character limit" },
        ],
    },
    splitInSlowmode: {
        type: OptionType.BOOLEAN,
        description: "Allow splitting in slowmode when its delay is within the configured maximum.",
        default: false,
    },
    slowmodeMax: {
        type: OptionType.SLIDER,
        description: "Maximum slowmode duration allowed when splitting messages.",
        markers: [1, 2, 3, 5, 10, 15, 20, 30],
        default: 5,
    },
});

let premiumType = 0;
const channelSlowmodes = new Map<string, number>();

function findSplitIndex(content: string, limit: number, mode: SplitMode): number {
    if (mode === "characters") return limit;

    const boundary = mode === "newlines" ? "\n" : " ";
    const preferredBoundary = content.lastIndexOf(boundary, limit - 1);

    if (preferredBoundary > 0) return preferredBoundary + boundary.length;
    if (mode === "newlines") {
        const spaceBoundary = content.lastIndexOf(" ", limit - 1);
        if (spaceBoundary > 0) return spaceBoundary + 1;
    }

    return limit;
}

function splitMessage(content: string, limit: number, mode: SplitMode): string[] {
    if (limit < 1) return [];

    const chunks: string[] = [];
    let remaining = content;

    while (remaining.length > limit) {
        const splitIndex = findSplitIndex(remaining, limit, mode);
        chunks.push(remaining.slice(0, splitIndex));
        remaining = remaining.slice(splitIndex);
    }

    if (remaining) chunks.push(remaining);
    return chunks;
}

function recordChannels(channels: unknown): void {
    if (!Array.isArray(channels)) return;
    for (const ch of channels) {
        if (ch && typeof ch.id === "string" && typeof ch.rate_limit_per_user === "number") {
            channelSlowmodes.set(ch.id, ch.rate_limit_per_user);
        }
    }
}

function getSplitMode(): SplitMode {
    const val = settings.store.splitMode;
    return VALID_MODES.has(val as SplitMode) ? (val as SplitMode) : "newlines";
}

function scheduleRemainingChunks(channelId: string, chunks: string[], delayMs: number): void {
    let index = 0;
    const total = chunks.length + 1;

    const sendNext = () => {
        if (index >= chunks.length) return;
        const content = chunks[index];
        RestAPI.post({ url: `/channels/${channelId}/messages`, body: { content } })
            .then(() => {
                index++;
                if (index < chunks.length) {
                    setTimeout(sendNext, delayMs);
                }
            })
            .catch(() => {
                native.showToast?.(`Only ${index + 1}/${total} message parts were sent.`);
            });
    };

    setTimeout(sendNext, delayMs);
}

definePlugin({
    name: "SplitLargeMessages",
    description: "Splits oversized messages into Discord-sized chunks before sending.",
    authors: [
        { name: "Reycko", id: "1123725368004726794" },
        { name: "justjxke", id: "852558183087472640" },
    ],
    tags: ["Chat", "Utility"],
    settings,

    start() {
        channelSlowmodes.clear();
    },

    stop() {
        channelSlowmodes.clear();
        premiumType = 0;
    },

    gateway: {
        READY(data: { user?: { premium_type?: number }; guilds?: { channels?: unknown[] }[] }) {
            if (typeof data?.user?.premium_type === "number") {
                premiumType = data.user.premium_type;
            }
            if (Array.isArray(data?.guilds)) {
                for (const g of data.guilds) recordChannels(g?.channels);
            }
        },
        GUILD_CREATE(data: { channels?: unknown[] }) {
            recordChannels(data?.channels);
        },
        CHANNEL_CREATE(data: { id?: string; rate_limit_per_user?: number }) {
            if (typeof data?.id === "string" && typeof data.rate_limit_per_user === "number") {
                channelSlowmodes.set(data.id, data.rate_limit_per_user);
            }
        },
        CHANNEL_UPDATE(data: { id?: string; rate_limit_per_user?: number }) {
            if (typeof data?.id === "string" && typeof data.rate_limit_per_user === "number") {
                channelSlowmodes.set(data.id, data.rate_limit_per_user);
            }
        },
    },

    onBeforeMessageSend(channelId, message) {
        const limit = premiumType === 2 ? NITRO_MESSAGE_LIMIT : MESSAGE_LIMIT;
        if (!message.content || message.content.length <= limit) return;

        const slowmode = channelSlowmodes.get(channelId) ?? 0;
        if (slowmode > 0 && (!settings.store.splitInSlowmode || slowmode > settings.store.slowmodeMax)) {
            native.showToast?.("Cannot split this message because of the channel's slowmode.");
            return { cancel: true };
        }

        const chunks = splitMessage(message.content, limit, getSplitMode());
        if (chunks.length <= 1) return;

        const configuredDelay = Math.max(0.5, Number(settings.store.sendDelay) || 1) * 1000;
        const delayMs = slowmode > 0 ? Math.max(configuredDelay, slowmode * 1000 + SLOWMODE_BUFFER_MS) : configuredDelay;

        // Let Phoenix send chunk 0 natively, then deliver the remaining chunks via REST.
        scheduleRemainingChunks(channelId, chunks.slice(1), delayMs);
        message.content = chunks[0];
    },
});
