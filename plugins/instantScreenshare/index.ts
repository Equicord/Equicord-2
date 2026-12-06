const { OptionType, definePlugin, definePluginSettings, gateway, stores, storage, native } = equicord;

const SOURCE_KEY = "preferredSource";

const settings = definePluginSettings({
    streamMedia: {
        type: OptionType.COMPONENT,
        description: "Choose default stream source preset",
        render(): Equicord.UiNode {
            const current = storage.get<string>(SOURCE_KEY, "screen:0");
            return {
                type: "stack",
                gap: 6,
                children: [
                    { type: "text", text: "Preferred Instant Screenshare source identifier:", color: "muted" },
                    {
                        type: "input",
                        id: "source-id",
                        value: current,
                        placeholder: "screen:0",
                        action: "set-source",
                    },
                ],
            };
        },
        onAction(action: string, value?: string) {
            if (action === "set-source" && typeof value === "string") {
                storage.set(SOURCE_KEY, value.trim() || "screen:0");
            }
        },
    },
    includeVideoDevices: {
        type: OptionType.BOOLEAN,
        description: "Include video input devices (cameras, capture cards) in the source list",
        default: false,
    },
    autoMute: {
        type: OptionType.BOOLEAN,
        description: "Automatically mute your microphone when joining a voice channel",
        default: false,
    },
    autoDeafen: {
        type: OptionType.BOOLEAN,
        description: "Automatically deafen when joining a voice channel (also mutes you)",
        default: false,
    },
    instantScreenshare: {
        type: OptionType.BOOLEAN,
        description: "Enables automatic screenshare feature",
        default: true,
    },
    keybindScreenshare: {
        type: OptionType.BOOLEAN,
        description: "Screenshare by keybind in discord keybind settings",
        restartNeeded: true,
        default: false,
    },
    focusDiscord: {
        type: OptionType.BOOLEAN,
        description: "Only start screenshare with keybind when Discord is focused",
        default: true,
    },
    toolboxManagement: {
        type: OptionType.BOOLEAN,
        description: "Enable/Disable Instant Screenshare",
        default: true,
        hidden: true,
    },
});

let lastChannelId: string | null = null;
let hasStreamed = false;

function triggerStreamCreate(guildId: string | null, channelId: string): void {
    const type = guildId ? "guild" : "call";
    gateway.send(18, {
        type,
        guild_id: guildId ?? null,
        channel_id: channelId,
        preferred_region: null,
    });
    hasStreamed = true;
}

definePlugin({
    name: "InstantScreenshare",
    description: "Instantly screenshare when joining a voice channel with support for desktop sources, windows, and video input devices (cameras, capture cards)",
    tags: ["Media", "Voice"],
    authors: [
        { name: "HAHALOSAH", id: "903418691268513883" },
        { name: "thororen", id: "848339671629299742" },
        { name: "mja00", id: "108698087769260032" },
    ],
    settings,

    start() {
        lastChannelId = null;
        hasStreamed = false;
    },

    stop() {
        lastChannelId = null;
        hasStreamed = false;
    },

    gateway: {
        VOICE_STATE_UPDATE(data: Record<string, any>) {
            const me = stores.me();
            if (!me?.id || data?.user_id !== me.id) return;

            const channelId: string | null = data.channel_id ?? null;
            const guildId: string | null = data.guild_id ?? null;

            if (!channelId) {
                lastChannelId = null;
                hasStreamed = false;
                return;
            }

            if (channelId === lastChannelId && hasStreamed) return;
            lastChannelId = channelId;

            if (!settings.store.instantScreenshare || !settings.store.toolboxManagement) return;

            if (settings.store.autoDeafen && !data.self_deaf) {
                gateway.send(4, {
                    guild_id: guildId,
                    channel_id: channelId,
                    self_mute: true,
                    self_deaf: true,
                });
            } else if (settings.store.autoMute && !data.self_mute) {
                gateway.send(4, {
                    guild_id: guildId,
                    channel_id: channelId,
                    self_mute: true,
                    self_deaf: Boolean(data.self_deaf),
                });
            }

            triggerStreamCreate(guildId, channelId);
            native.showToast?.("InstantScreenshare: started stream in voice channel");
        },
    },
});
