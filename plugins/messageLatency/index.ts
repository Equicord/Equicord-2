const { OptionType, definePlugin, definePluginSettings } = equicord;

const DISCORD_EPOCH = 1420070400000n;
let selfId: string | null = null;

function snowflakeToMs(id: unknown): number | null {
    if (typeof id !== "string" || !/^\d{17,20}$/.test(id)) return null;
    try {
        return Number((BigInt(id) >> 22n) + DISCORD_EPOCH);
    } catch {
        return null;
    }
}

function formatLatency(deltaMs: number): string {
    if (settings.store.showMillis || deltaMs < 1000) {
        return `${Math.round(deltaMs)}ms`;
    }
    const secs = deltaMs / 1000;
    return `${secs >= 10 ? Math.round(secs) : secs.toFixed(1)}s`;
}

const settings = definePluginSettings({
    latency: {
        type: OptionType.NUMBER,
        description: "Threshold in seconds for latency indicator",
        default: 2,
    },
    detectDiscordKotlin: {
        type: OptionType.BOOLEAN,
        description: "Detect old Discord Android clients",
        default: true,
    },
    showMillis: {
        type: OptionType.BOOLEAN,
        description: "Show milliseconds",
        default: false,
    },
    ignoreSelf: {
        type: OptionType.BOOLEAN,
        description: "Don't add indicator to your own messages",
        default: false,
    },
});

definePlugin({
    name: "MessageLatency",
    description: "Displays an indicator for messages that took ≥n seconds to send",
    authors: [{ name: "arHSM", id: "841509053422632990" }],
    tags: ["Chat", "Utility"],
    settings,

    stop() {
        selfId = null;
    },

    gateway: {
        READY(data: { user?: { id?: string } }) {
            if (typeof data?.user?.id === "string") selfId = data.user.id;
        },
    },

    gatewayBefore: {
        MESSAGE_CREATE(msg: Record<string, any>) {
            if (!msg || typeof msg.content !== "string") return;
            if (settings.store.ignoreSelf && selfId && msg.author?.id === selfId) return;
            const idMs = snowflakeToMs(msg.id);
            const nonceMs = snowflakeToMs(msg.nonce);
            if (idMs === null || nonceMs === null) return;
            const deltaMs = idMs - nonceMs;
            const thresholdMs = Math.max(0, Number(settings.store.latency) || 2) * 1000;
            if (deltaMs < thresholdMs) return;

            const tag = `-# ⏱ ${formatLatency(deltaMs)} latency`;
            if (!msg.content.includes(tag)) {
                msg.content = msg.content ? `${msg.content}\n${tag}` : tag;
                return msg;
            }
        },
    },
});
