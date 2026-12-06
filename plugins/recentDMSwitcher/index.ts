const { OptionType, definePlugin, definePluginSettings, dataStore, stores, messages, native } = equicord;

const STORAGE_KEY = "RecentDMSwitcher_history";
let recentDmIds: string[] = [];

const settings = definePluginSettings({
    visualStyle: {
        type: OptionType.SELECT,
        description: "Visual indicator style while cycling",
        options: [
            { label: "Overlay (Alt+Tab style)", value: "overlay", default: true },
            { label: "Toast (status message)", value: "toast" },
            { label: "Off", value: "off" },
        ],
    },
    overlayMode: {
        type: OptionType.SELECT,
        description: "Overlay content",
        options: [
            { label: "Row of recent", value: "row", default: true },
            { label: "Current only", value: "current" },
        ],
    },
    amountOfUsers: {
        type: OptionType.SLIDER,
        description: "Number of users to show in overlay",
        markers: [10, 20, 30, 40, 50],
        default: 20,
    },
    overlayRowLength: {
        type: OptionType.SLIDER,
        description: "Number of recent DMs to show in row",
        markers: [3, 4, 5, 6, 7],
        default: 5,
    },
    overlayShowAvatars: {
        type: OptionType.BOOLEAN,
        description: "Show avatars in overlay",
        default: true,
    },
    toastDurationMs: {
        type: OptionType.SLIDER,
        description: "Toast hide delay (ms)",
        markers: [300, 500, 600, 800, 1000, 1500, 2000],
        default: 600,
    },
    clearRdms: {
        type: OptionType.COMPONENT,
        description: "Testing utility: Clear RDMS list",
        render(): Equicord.UiNode {
            return {
                type: "button",
                id: "clear-rdms",
                label: "Clear RDMS History",
                variant: "danger",
                action: "clear",
            };
        },
        onAction(action: string) {
            if (action === "clear") {
                recentDmIds = [];
                void dataStore.set(STORAGE_KEY, []);
                native.showToast?.("Cleared RDMS history");
            }
        },
    },
});

function touchDm(channelId: string): void {
    const ch = stores.channel(channelId);
    if (!ch || ch.guild_id) return;
    recentDmIds = [channelId, ...recentDmIds.filter(id => id !== channelId)].slice(
        0,
        Number(settings.store.amountOfUsers) || 20,
    );
    void dataStore.set(STORAGE_KEY, recentDmIds);
}

definePlugin({
    name: "RecentDMSwitcher",
    description: "Ctrl+Tab between most recently used DMs (Ctrl+Shift+Tab reverse)",
    tags: ["Chat", "Utility"],
    authors: [{ name: "mmeta", id: "297075664530440192" }],
    settings,

    async start() {
        const saved = await dataStore.get<string[]>(STORAGE_KEY);
        if (Array.isArray(saved)) recentDmIds = saved.filter(x => typeof x === "string");
    },

    onBeforeMessageSend(channelId: string) {
        if (channelId) touchDm(channelId);
    },

    gateway: {
        MESSAGE_CREATE(data: Record<string, any>) {
            if (typeof data?.channel_id === "string" && !data.guild_id) {
                touchDm(data.channel_id);
            }
        },
    },

    commands: [
        {
            name: "recentdms",
            description: "List your most recently used DM channels",
            execute(ctx) {
                if (!recentDmIds.length) {
                    messages.sendBotMessage(ctx.channelId, "No recent DMs recorded yet.");
                    return { cancel: true };
                }
                const lines = recentDmIds.slice(0, 10).map((id, idx) => {
                    const ch = stores.channel(id);
                    const name = ch?.name || ch?.recipients?.[0]?.username || id;
                    return `${idx + 1}. ${name} (https://discord.com/channels/@me/${id})`;
                });
                messages.sendBotMessage(ctx.channelId, lines.join("\n"));
                return { cancel: true };
            },
        },
    ],
});
