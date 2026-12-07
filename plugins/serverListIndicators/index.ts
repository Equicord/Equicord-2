const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, native } = equicord;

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

const MODE_LABELS: Record<number, string> = {
    [IndicatorType.FRIEND]: "Only online friend count",
    [IndicatorType.SERVER]: "Only server count",
    [IndicatorType.BOTH]: "Both server and online friend counts",
};

function getIndicatorStats() {
    const guildCount = stores.guilds().length;
    const friends = stores.friends();
    const onlineFriends = friends.filter(f => {
        const p = stores.presence(String(f?.id ?? ""));
        return p?.status && p.status !== "offline";
    });
    return { guildCount, totalFriends: friends.length, onlineFriends };
}

let removeSlot: (() => void) | null = null;

function refreshIndicatorLabel(): void {
    if (!removeSlot) return;
    const { guildCount, onlineFriends } = getIndicatorStats();
    const mode = Number(settings.store.mode) || IndicatorType.FRIEND;
    const label = mode === IndicatorType.SERVER
        ? `${guildCount} Srv`
        : mode === IndicatorType.BOTH
            ? `${onlineFriends.length}F ${guildCount}S`
            : `${onlineFriends.length} On`;
    ui.serverList.update("server-list-indicators", { label });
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
            label: "Server & Friend Indicators",
            mode: settings.store.mode,
            onClick() {
                const { guildCount, totalFriends, onlineFriends } = getIndicatorStats();
                const currentMode = Number(settings.store.mode) || IndicatorType.FRIEND;
                const nextMode = currentMode === IndicatorType.FRIEND
                    ? IndicatorType.SERVER
                    : currentMode === IndicatorType.SERVER
                        ? IndicatorType.BOTH
                        : IndicatorType.FRIEND;
                const previewNames = onlineFriends
                    .slice(0, 10)
                    .map(f => String(f?.user?.global_name || f?.user?.username || f?.id))
                    .join(", ");
                const lines = [
                    `Servers: ${guildCount}`,
                    `Online Friends: ${onlineFriends.length}/${totalFriends}`,
                    `Current Mode: ${MODE_LABELS[currentMode] || "Unknown"}`,
                ];
                if (previewNames) lines.push(`Online now: ${previewNames}`);
                ui.modals.confirm({
                    title: "Server & Friend Indicators",
                    body: lines.join("\n"),
                    confirmText: `Switch to: ${MODE_LABELS[nextMode]}`,
                    onConfirm() {
                        settings.store.mode = nextMode;
                        refreshIndicatorLabel();
                        native.showToast?.(`ServerListIndicators mode: ${MODE_LABELS[nextMode]}`, "info");
                    },
                });
            },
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
