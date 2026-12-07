const { OptionType, definePlugin, definePluginSettings, dataStore, stores, messages, native, ui } = equicord;

const STORAGE_KEY = "RecentDMSwitcher_history";
let recentDmIds: string[] = [];
let removeHeaderBtn: (() => void) | undefined;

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
                native.showToast?.("Cleared RDMS history", "success");
            }
        },
    },
});

function isDmChannel(ch: Record<string, any> | undefined): boolean {
    if (!ch) return false;
    if (typeof ch.type === "number") return ch.type === 1 || ch.type === 3;
    return !ch.guild_id;
}

function formatDmName(id: string): string {
    const ch = stores.channel(id);
    if (!ch) return id;
    if (ch.name) return String(ch.name);
    if (Array.isArray(ch.recipients) && ch.recipients.length > 0) {
        const names = ch.recipients
            .map((r: any) => {
                if (typeof r === "string") {
                    const u = stores.user(r);
                    return u?.global_name || u?.username || r;
                }
                return r?.global_name || r?.username || r?.id || "";
            })
            .filter(Boolean);
        if (names.length) return names.join(", ");
    }
    return ch.type === 3 ? "Group DM" : "DM";
}

function touchDm(channelId: string): void {
    const ch = stores.channel(channelId);
    if (!isDmChannel(ch)) return;
    const limit = Math.max(1, Number(settings.store.amountOfUsers) || 20);
    recentDmIds = [channelId, ...recentDmIds.filter(id => id !== channelId)].slice(0, limit);
    void dataStore.set(STORAGE_KEY, recentDmIds);
}

function formatRecentLines(): string[] {
    const limit = Math.max(1, Number(settings.store.amountOfUsers) || 20);
    return recentDmIds.slice(0, limit).map((id, idx) => `${idx + 1}. ${formatDmName(id)} (https://discord.com/channels/@me/${id})`);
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
        removeHeaderBtn = ui.headerBar.add("recent-dm-switcher", {
            icon: "icons/Chat.svg",
            tooltip: "Recent DMs",
            color: "default",
            onClick() {
                const lines = formatRecentLines();
                ui.modals.alert(
                    `Recent DMs (${recentDmIds.length})`,
                    lines.length ? lines.join("\n") : "No recent DMs recorded yet.",
                );
            },
        });
    },

    stop() {
        removeHeaderBtn?.();
        removeHeaderBtn = undefined;
        recentDmIds = [];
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
        CHANNEL_DELETE(data: Record<string, any>) {
            const id = typeof data?.id === "string" ? data.id : "";
            if (!id) return;
            const next = recentDmIds.filter(x => x !== id);
            if (next.length !== recentDmIds.length) {
                recentDmIds = next;
                void dataStore.set(STORAGE_KEY, recentDmIds);
            }
        },
    },

    commands: [
        {
            name: "recentdms",
            description: "List or clear your most recently used DM channels",
            usage: "/recentdms [clear]",
            execute(ctx) {
                if ((ctx.args[0] || "").toLowerCase() === "clear") {
                    recentDmIds = [];
                    void dataStore.set(STORAGE_KEY, []);
                    messages.sendBotMessage(ctx.channelId, "Cleared recent DM history.");
                    return { cancel: true };
                }
                const lines = formatRecentLines();
                if (!lines.length) {
                    messages.sendBotMessage(ctx.channelId, "No recent DMs recorded yet.");
                    return { cancel: true };
                }
                messages.sendBotMessage(ctx.channelId, lines.join("\n"));
                return { cancel: true };
            },
        },
    ],
});
