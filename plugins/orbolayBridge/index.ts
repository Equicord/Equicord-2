const { OptionType, definePlugin, definePluginSettings, native, localSocket, stores, gateway } = equicord;

const settings = definePluginSettings({
    port: {
        type: OptionType.NUMBER,
        description: "Port to connect to",
        default: 6888,
        restartNeeded: true,
    },
    openConfig: {
        type: OptionType.COMPONENT,
        description: "Open Orbolay settings",
        render(): Equicord.UiNode {
            return { type: "button", id: "orbolay-cfg", label: "Open Orbolay settings", action: "open-config" };
        },
        onAction(action: string) {
            if (action === "open-config") {
                native.showToast?.(`Orbolay bridge configured for port ${settings.store.port}.`);
            }
        },
    },
});

let ws: ReturnType<typeof localSocket.connectWs> | null = null;
let wsOpen = false;
let currentGuildId: string | null = null;
let currentChannelId: string | null = null;
let selfMute = false;
let selfDeaf = false;

function sendOrbolay(payload: Record<string, any>) {
    if (!ws || !wsOpen) return;
    try {
        ws.send(payload);
    } catch {
        // ignore dropped local socket
    }
}

definePlugin({
    name: "OrbolayBridge",
    description: "Bridge plugin to connect Orbolay to Discord",
    tags: ["Utility", "Voice"],
    authors: [{ name: "SpikeHD", id: "221757857836564485" }],
    settings,

    start() {
        const port = Math.max(1, Math.min(65535, Number(settings.store.port) || 6888));
        try {
            ws = localSocket.connectWs(`ws://127.0.0.1:${port}/`, {
                onOpen() {
                    wsOpen = true;
                    const userId = stores.me()?.id;
                    if (userId) sendOrbolay({ cmd: "REGISTER_CONFIG", userId });
                },
                onMessage(raw) {
                    try {
                        const msg = JSON.parse(raw);
                        if (msg.cmd === "TOGGLE_MUTE" && currentChannelId) {
                            selfMute = !selfMute;
                            gateway.send(4, { guild_id: currentGuildId, channel_id: currentChannelId, self_mute: selfMute, self_deaf: selfDeaf });
                        } else if (msg.cmd === "TOGGLE_DEAF" && currentChannelId) {
                            selfDeaf = !selfDeaf;
                            gateway.send(4, { guild_id: currentGuildId, channel_id: currentChannelId, self_mute: selfMute, self_deaf: selfDeaf });
                        } else if (msg.cmd === "DISCONNECT") {
                            gateway.send(4, { guild_id: currentGuildId, channel_id: null, self_mute: selfMute, self_deaf: selfDeaf });
                        }
                    } catch { }
                },
                onClose() {
                    wsOpen = false;
                    ws = null;
                },
                onError() {
                    wsOpen = false;
                },
            });
        } catch {
            ws = null;
        }
    },

    stop() {
        wsOpen = false;
        ws?.close();
        ws = null;
    },

    gateway: {
        VOICE_STATE_UPDATE(data: Record<string, any>) {
            const me = stores.me()?.id;
            const uid = String(data?.user_id ?? "");
            if (me && uid === me) {
                currentGuildId = data.guild_id ? String(data.guild_id) : null;
                currentChannelId = data.channel_id ? String(data.channel_id) : null;
                selfMute = Boolean(data.self_mute);
                selfDeaf = Boolean(data.self_deaf);
            }
            sendOrbolay({
                cmd: "VOICE_STATE_UPDATE",
                userId: uid,
                channelId: data.channel_id ?? null,
                mute: Boolean(data.mute || data.self_mute),
                deaf: Boolean(data.deaf || data.self_deaf),
                streaming: Boolean(data.self_stream),
            });
        },
        MESSAGE_CREATE(data: Record<string, any>) {
            if (!data?.content) return;
            sendOrbolay({
                cmd: "MESSAGE_CREATE",
                channelId: String(data.channel_id ?? ""),
                author: String(data.author?.username ?? ""),
                content: String(data.content).slice(0, 200),
            });
        },
    },
});
