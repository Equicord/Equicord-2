const { OptionType, definePlugin, definePluginSettings, ui, stores, messages } = equicord;

const IndicatorType = {
    SERVER: 1,
    FRIEND: 2,
    BOTH: 3,
} as const;

const settings = definePluginSettings({
    mode: {
        description: "Mode",
        type: OptionType.SELECT,
        options: [
            { label: "Only online friend count", value: IndicatorType.FRIEND, default: true },
            { label: "Only server count", value: IndicatorType.SERVER },
            { label: "Both server and online friend counts", value: IndicatorType.BOTH },
        ],
    },
});

let removeSlot: (() => void) | null = null;

definePlugin({
    name: "ServerListIndicators",
    description: "Add online friend count or server count in the server list",
    tags: ["Servers", "Appearance"],
    authors: [
        { name: "rini", id: "0" },
        { name: "Panniku", id: "703634705152606318" },
    ],
    settings,

    start() {
        removeSlot = ui.serverList.add("server-list-indicators", {
            label: "Server & Friend Indicators",
            mode: settings.store.mode,
        });
    },

    stop() {
        removeSlot?.();
        removeSlot = null;
    },

    commands: [
        {
            name: "serverstats",
            description: "Show your server count and online friend count",
            execute(ctx) {
                const guildCount = stores.guilds().length;
                const friends = stores.friends();
                const onlineFriends = friends.filter(f => {
                    const p = stores.presence(String(f?.id ?? ""));
                    return p?.status && p.status !== "offline";
                }).length;
                messages.sendBotMessage(ctx.channelId, `Servers: ${guildCount} | Online Friends: ${onlineFriends}/${friends.length}`);
                return { cancel: true };
            },
        },
    ],
});
