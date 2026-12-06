const { OptionType, definePlugin, definePluginSettings, ui, messages, RestAPI } = equicord;

const settings = definePluginSettings({
    keyBind: {
        description: "The key to toggle trash when pressed.",
        type: OptionType.STRING,
        default: "KeyZ",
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

let removeMenu: (() => void) | null = null;

definePlugin({
    name: "FastDeleteChannels",
    description: "Adds a trash icon to delete channels",
    tags: ["Servers", "Utility"],
    authors: [{ name: "thororen", id: "848339671629299742" }],
    settings,

    start() {
        removeMenu = ui.contextMenus.add("channel-context", {
            id: "vc-fast-delete-channel",
            label: "Fast Delete Channel",
            danger: true,
        });
    },

    stop() {
        removeMenu?.();
        removeMenu = null;
    },

    commands: [
        {
            name: "delchannel",
            description: "Quickly delete a channel by ID via Discord REST API",
            usage: "/delchannel <channelId>",
            execute(ctx) {
                const channelId = (ctx.args[0] || "").trim();
                if (!channelId) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /delchannel <channelId>");
                    return { cancel: true };
                }
                void RestAPI.del(`/channels/${channelId}`)
                    .then(() => {
                        messages.sendBotMessage(ctx.channelId, `FastDeleteChannels: deleted channel ${channelId}.`);
                    })
                    .catch(() => {
                        messages.sendBotMessage(ctx.channelId, `FastDeleteChannels: failed to delete channel ${channelId}.`);
                    });
                return { cancel: true };
            },
        },
    ],
});
