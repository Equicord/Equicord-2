const { definePlugin, dataStore, stores, messages, native, notices } = equicord;

const STORE_KEY = "KeepCurrentChannel_previousData";
const CHANNEL_ACTIVITY_RE = /^\/channels\/(\d+)\/(?:messages(?:\/\d+\/ack)?|typing)(?:\?|$)/;

interface SavedLocation {
    guildId: string | null;
    channelId: string;
    savedAt: number;
}

let lastLocation: SavedLocation | null = null;
let activeNoticeId: string | null = null;

function rememberLocation(channelId: string): void {
    if (!channelId) return;
    if (lastLocation?.channelId === channelId) return;
    const ch = stores.channel(channelId);
    lastLocation = {
        guildId: ch?.guild_id ?? null,
        channelId,
        savedAt: Date.now(),
    };
    void dataStore.set(STORE_KEY, lastLocation);
}

definePlugin({
    name: "KeepCurrentChannel",
    description: "Attempt to navigate to the channel you were in before switching accounts or loading Discord.",
    tags: ["Utility", "Organisation"],
    authors: [{ name: "Nuckyz", id: "235834946571337729" }],

    async start() {
        const saved = await dataStore.get<SavedLocation>(STORE_KEY);
        if (saved && typeof saved.channelId === "string") {
            lastLocation = saved;
        }
    },

    stop() {
        if (activeNoticeId) {
            notices.dismiss(activeNoticeId);
            activeNoticeId = null;
        }
        lastLocation = null;
    },

    onBeforeMessageSend(channelId: string) {
        if (channelId) rememberLocation(channelId);
    },

    onBeforeRestRequest(req) {
        if (req.method !== "GET" && req.method !== "POST") return;
        const m = CHANNEL_ACTIVITY_RE.exec(req.url);
        if (m?.[1]) rememberLocation(m[1]);
    },

    gateway: {
        READY() {
            if (lastLocation?.channelId) {
                const ch = stores.channel(lastLocation.channelId);
                if (ch) {
                    const label = ch.name ? `#${ch.name}` : lastLocation.channelId;
                    const target = lastLocation;
                    native.showToast?.(`KeepCurrentChannel: last channel was ${label}`);
                    if (activeNoticeId) notices.dismiss(activeNoticeId);
                    activeNoticeId = notices.show({
                        type: "GENERIC",
                        message: `KeepCurrentChannel: return to your previous channel (${label})`,
                        buttonText: "Jump",
                        onOkClick() {
                            native.openExternal?.(`discord://-/channels/${target.guildId || "@me"}/${target.channelId}`);
                            if (activeNoticeId) {
                                notices.dismiss(activeNoticeId);
                                activeNoticeId = null;
                            }
                        },
                    });
                }
            }
        },
        CHANNEL_DELETE(data: Record<string, any>) {
            if (data?.id && lastLocation?.channelId === String(data.id)) {
                lastLocation = null;
                void dataStore.del(STORE_KEY);
            }
        },
        GUILD_DELETE(data: Record<string, any>) {
            if (data?.id && !data?.unavailable && lastLocation?.guildId === String(data.id)) {
                lastLocation = null;
                void dataStore.del(STORE_KEY);
            }
        },
    },

    commands: [
        {
            name: "lastchannel",
            description: "Show or copy the link to your last remembered channel",
            execute(ctx) {
                if (!lastLocation?.channelId) {
                    messages.sendBotMessage(ctx.channelId, "KeepCurrentChannel: no previous channel recorded yet.");
                    return { cancel: true };
                }
                const url = `https://discord.com/channels/${lastLocation.guildId || "@me"}/${lastLocation.channelId}`;
                native.copyToClipboard?.(url);
                messages.sendBotMessage(ctx.channelId, `Last remembered channel: ${url}`);
                return { cancel: true };
            },
        },
    ],
});
