const { OptionType, definePlugin, definePluginSettings, gateway, stores, messages } = equicord;

const settings = definePluginSettings({
    keyBind: {
        description: "The key to toggle webcam when pressed.",
        type: OptionType.STRING,
        default: "KeyX",
    },
    reqCtrl: {
        description: "Require control to be held.",
        type: OptionType.BOOLEAN,
        default: true,
    },
    reqShift: {
        description: "Require shift to be held.",
        type: OptionType.BOOLEAN,
        default: true,
    },
    reqAlt: {
        description: "Require alt to be held.",
        type: OptionType.BOOLEAN,
        default: false,
    },
});

let selfVideo = false;
let currentGuildId: string | null = null;
let currentChannelId: string | null = null;
let selfMute = false;
let selfDeaf = false;

definePlugin({
    name: "ToggleVideoBind",
    description: "Adds a customizable bind to toggle webcam.",
    tags: ["Utility", "Voice"],
    authors: [{ name: "mochie", id: "1043599230247374869" }],
    settings,

    gateway: {
        VOICE_STATE_UPDATE(data: Record<string, any>) {
            const me = stores.me()?.id;
            if (!me || String(data?.user_id ?? "") !== me) return;
            currentGuildId = data.guild_id ? String(data.guild_id) : null;
            currentChannelId = data.channel_id ? String(data.channel_id) : null;
            selfMute = Boolean(data.self_mute);
            selfDeaf = Boolean(data.self_deaf);
            selfVideo = Boolean(data.self_video);
        },
    },

    commands: [
        {
            name: "togglevideo",
            description: "Toggle your webcam video state in the current voice channel",
            execute(ctx) {
                if (!currentChannelId) {
                    messages.sendBotMessage(ctx.channelId, "Join a voice channel before toggling video.");
                    return { cancel: true };
                }
                selfVideo = !selfVideo;
                gateway.send(4, {
                    guild_id: currentGuildId,
                    channel_id: currentChannelId,
                    self_mute: selfMute,
                    self_deaf: selfDeaf,
                    self_video: selfVideo,
                });
                messages.sendBotMessage(ctx.channelId, `Camera ${selfVideo ? "enabled" : "disabled"}.`);
                return { cancel: true };
            },
        },
    ],
});
