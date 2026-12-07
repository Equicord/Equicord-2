const { OptionType, definePlugin, definePluginSettings, dataStore, ui, stores, messages, native } = equicord;

const STORE_KEY = "Ghosted_unansweredDms";
let ghostedDms: Record<string, { lastMessageAt: number; authorId: string; }> = {};

const settings = definePluginSettings({
    showIndicator: {
        type: OptionType.BOOLEAN,
        description: "Show the ghost counter at the top of the server list",
        default: true,
        restartNeeded: false,
    },
    showDmIcons: {
        type: OptionType.BOOLEAN,
        description: "Show ghost icons next to individual DMs",
        default: true,
        restartNeeded: false,
    },
    ignoreGroupDms: {
        type: OptionType.BOOLEAN,
        description: "Exclude all group dms from ghosting",
        default: false,
    },
    exemptedChannels: {
        type: OptionType.STRING,
        description: "Comma-separated list of channel IDs to exempt from ghosting (right-click a DM channel to copy its ID)",
        default: "",
        restartNeeded: false,
    },
    ignoreBots: {
        type: OptionType.BOOLEAN,
        description: "Ignore DMs from bots",
        default: true,
        restartNeeded: false,
    },
    maxInactiveTimeMs: {
        type: OptionType.SELECT,
        description: "Only ghost DMs active within this timeframe",
        options: [
            { label: "No limit", value: 0, default: true },
            { label: "1 hour", value: 60 * 60 * 1000 },
            { label: "1 day", value: 24 * 60 * 60 * 1000 },
            { label: "1 week", value: 7 * 24 * 60 * 60 * 1000 },
            { label: "1 month", value: 30 * 24 * 60 * 60 * 1000 },
        ],
        restartNeeded: false,
    },
});

function isExempt(channelId: string): boolean {
    const raw = String(settings.store.exemptedChannels || "");
    if (!raw.trim()) return false;
    return raw.split(",").map(s => s.trim()).includes(channelId);
}

function getActiveGhostedEntries(): [string, { lastMessageAt: number; authorId: string; }][] {
    const maxMs = Number(settings.store.maxInactiveTimeMs ?? 0);
    const now = Date.now();
    return Object.entries(ghostedDms).filter(([cid, info]) => {
        if (isExempt(cid)) return false;
        if (settings.store.ignoreBots && stores.user(info.authorId)?.bot) return false;
        if (settings.store.ignoreGroupDms && stores.channel(cid)?.type === 3) return false;
        if (maxMs > 0 && now - info.lastMessageAt > maxMs) return false;
        return true;
    });
}

function formatGhostedLines(entries: [string, { lastMessageAt: number; authorId: string; }][]): string[] {
    return entries.map(([cid, info]) => {
        const u = stores.user(info.authorId);
        const name = u?.global_name || u?.username || info.authorId;
        return `${name} — https://discord.com/channels/@me/${cid}`;
    });
}

const cleanups: (() => void)[] = [];

function refreshGhostedBadge(): void {
    const count = getActiveGhostedEntries().length;
    ui.serverList.update("ghosted-counter", {
        label: count ? `DMs · ${count}` : "Unanswered DMs",
        tooltip: `${count} unanswered DMs`,
        showLabel: count > 0,
        active: count > 0,
    });
}

definePlugin({
    name: "Ghosted",
    description: "A cute ghost will appear if you don't answer their DMs",
    tags: ["Chat", "Utility"],
    authors: [
        { name: "Vei", id: "239414094799699968" },
        { name: "sadan", id: "521819891141967883" },
        { name: "justjxke", id: "852558183087472640" },
        { name: "i am me", id: "984392761929256980" },
    ],
    settings,

    async start() {
        const saved = await dataStore.get<Record<string, { lastMessageAt: number; authorId: string; }>>(STORE_KEY);
        if (saved && typeof saved === "object") ghostedDms = { ...saved };
        if (settings.store.showIndicator) {
            cleanups.push(
                ui.serverList.add("ghosted-counter", {
                    icon: "icons/ChatMarkUnread.svg",
                    label: "Ghosted DMs",
                    onClick() {
                        const entries = getActiveGhostedEntries();
                        if (!entries.length) {
                            native.showToast?.("Ghosted: no unanswered DMs — you're all caught up!", "success");
                            return;
                        }
                        const lines = formatGhostedLines(entries);
                        native.copyToClipboard?.(`https://discord.com/channels/@me/${entries[0][0]}`);
                        ui.modals.confirm({
                            title: `Ghosted DMs (${entries.length})`,
                            body: `${lines.join("\n")}\n\nCopied link to first unanswered DM.`,
                            confirmText: "Mark All Replied",
                            onConfirm() {
                                ghostedDms = {};
                                void dataStore.set(STORE_KEY, {});
                                refreshGhostedBadge();
                                native.showToast?.("Ghosted: cleared all ghosted DMs", "success");
                            },
                        });
                    },
                }),
            );
            refreshGhostedBadge();
        }
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },

    gateway: {
        MESSAGE_CREATE(data: Record<string, any>) {
            if (!data?.channel_id || data.guild_id) return;
            const channelId = String(data.channel_id);
            const me = stores.me();
            const authorId = String(data?.author?.id ?? "");
            if (!authorId) return;

            if (me?.id && authorId === me.id) {
                if (ghostedDms[channelId]) {
                    delete ghostedDms[channelId];
                    void dataStore.set(STORE_KEY, ghostedDms);
                    refreshGhostedBadge();
                }
                return;
            }

            if (isExempt(channelId)) return;
            if (settings.store.ignoreBots && data?.author?.bot) return;
            const ch = stores.channel(channelId);
            if (settings.store.ignoreGroupDms && Number(ch?.type) === 3) return;

            ghostedDms[channelId] = { lastMessageAt: Date.now(), authorId };
            void dataStore.set(STORE_KEY, ghostedDms);
            refreshGhostedBadge();
        },
    },

    commands: [
        {
            name: "ghosted",
            description: "List unanswered DMs waiting on a reply from you",
            execute(ctx) {
                const entries = getActiveGhostedEntries();
                if (!entries.length) {
                    messages.sendBotMessage(ctx.channelId, "No ghosted DMs! You're all caught up.");
                    return { cancel: true };
                }
                const lines = formatGhostedLines(entries);
                messages.sendBotMessage(ctx.channelId, `Ghosted DMs (${entries.length}):\n${lines.join("\n")}`);
                return { cancel: true };
            },
        },
    ],
});
