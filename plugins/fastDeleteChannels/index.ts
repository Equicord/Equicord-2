const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, RestAPI, native } = equicord;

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
            icon: "icons/Trash.svg",
            id: "vc-fast-delete-channel",
            label: "Fast Delete Channel",
            danger: true,
            onClick(event) {
                const channelId = event.channelId;
                if (!channelId) {
                    native.showToast?.("FastDeleteChannels: no channel in context (use /delchannel <channelId>)", "warning");
                    return;
                }
                const ch = stores.channel(channelId);
                if (!ch?.guild_id) {
                    native.showToast?.("Select a server channel.", "warning");
                    return;
                }
                const label = ch.name ? `#${ch.name} (${channelId})` : channelId;
                ui.modals.confirm({
                    title: "Fast Delete Channel",
                    body: `Permanently delete channel ${label}? This cannot be undone.`,
                    confirmText: "Delete Channel",
                    onConfirm() {
                        void RestAPI.del(`/channels/${channelId}`)
                            .then(() => {
                                native.showToast?.(`FastDeleteChannels: deleted ${label}`, "success");
                            })
                            .catch(() => {
                                native.showToast?.(`FastDeleteChannels: failed to delete ${label}`, "danger");
                            });
                    },
                });
            },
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
                if (!/^\d+$/.test(channelId) || !stores.channel(channelId)?.guild_id) {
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
