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
        onChange: refreshIndicatorLabel,
        options: [
            { label: "Only online friend count", value: IndicatorType.FRIEND, default: true },
            { label: "Only server count", value: IndicatorType.SERVER },
            { label: "Both server and online friend counts", value: IndicatorType.BOTH },
        ],
    },
});

function getIndicatorStats() {
    const guildCount = stores.guilds().length;
    const friends = stores.friends();
    const onlineFriends = friends.filter(f => {
        const p = stores.presence(String(f?.id ?? ""));
        return p?.status && p.status !== "offline" && p.status !== "invisible";
    });
    return { guildCount, totalFriends: friends.length, onlineFriends };
}

let removeSlot: (() => void) | null = null;

function refreshIndicatorLabel(): void {
    if (!removeSlot) return;
    const { guildCount, onlineFriends } = getIndicatorStats();
    const mode = Number(settings.store.mode) || IndicatorType.FRIEND;
    const children: Equicord.UiNode[] = [];
    if (mode & IndicatorType.FRIEND) {
        children.push({ type: "notice", icon: "icons/Friends.svg", text: String(onlineFriends.length) });
    }
    if (mode & IndicatorType.SERVER) {
        children.push({ type: "notice", icon: "icons/Server.svg", text: String(guildCount) });
    }
    ui.serverList.update("server-list-indicators", {
        label: "Server & Friend Indicators",
        tooltip: `${onlineFriends.length} online friends · ${guildCount} servers`,
        node: { type: "stack", gap: 2, children },
    });
}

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
            icon: "icons/Friends.svg",
            label: "Server & Friend Indicators",
            mode: settings.store.mode,
        });
        refreshIndicatorLabel();
    },

    stop() {
        removeSlot?.();
        removeSlot = null;
    },

    gateway: {
        READY() { refreshIndicatorLabel(); },
        GUILD_CREATE() { refreshIndicatorLabel(); },
        GUILD_DELETE() { refreshIndicatorLabel(); },
        PRESENCE_UPDATE() { refreshIndicatorLabel(); },
        RELATIONSHIP_ADD() { refreshIndicatorLabel(); },
        RELATIONSHIP_REMOVE() { refreshIndicatorLabel(); },
        RELATIONSHIP_UPDATE() { refreshIndicatorLabel(); },
    },

    commands: [
        {
            name: "serverstats",
            description: "Show your server count and online friend count",
            execute(ctx) {
                const { guildCount, totalFriends, onlineFriends } = getIndicatorStats();
                messages.sendBotMessage(ctx.channelId, `Servers: ${guildCount} | Online Friends: ${onlineFriends.length}/${totalFriends}`);
                return { cancel: true };
            },
        },
    ],
});
