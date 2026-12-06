const { definePlugin, dataStore, stores, messages, native } = equicord;

const STORE_KEY = "KeepCurrentChannel_previousData";

interface SavedLocation {
    guildId: string | null;
    channelId: string;
    savedAt: number;
}

let lastLocation: SavedLocation | null = null;

function rememberLocation(channelId: string): void {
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

    onBeforeMessageSend(channelId: string) {
        if (channelId) rememberLocation(channelId);
    },

    gateway: {
        READY() {
            if (lastLocation?.channelId) {
                const ch = stores.channel(lastLocation.channelId);
                if (ch) {
                    native.showToast?.(`KeepCurrentChannel: last channel was #${ch.name || lastLocation.channelId}`);
                }
            }
        },
        CHANNEL_DELETE(data: Record<string, any>) {
            if (data?.id && lastLocation?.channelId === String(data.id)) {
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
