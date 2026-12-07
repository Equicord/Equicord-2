const { OptionType, definePlugin, definePluginSettings, dataStore, ui, stores, messages, native } = equicord;

const PinOrder = {
    LastMessage: 0,
    Custom: 1,
} as const;

interface Category {
    id: string;
    name: string;
    color: number;
    collapsed: boolean;
    channels: string[];
}

const STORE_KEY = "PinDMs_pinnedChannels";
let pinned: string[] = [];
const cleanups: (() => void)[] = [];

const settings = definePluginSettings({
    pinOrder: {
        type: OptionType.SELECT,
        description: "Which order should pinned DMs be displayed in?",
        options: [
            { label: "Most recent message", value: PinOrder.LastMessage, default: true },
            { label: "Custom (right click channels to reorder)", value: PinOrder.Custom },
        ],
    },
    canCollapseDmSection: {
        type: OptionType.BOOLEAN,
        description: "Allow uncategorised DMs section to be collapsable",
        default: false,
    },
    dmSectionCollapsed: {
        type: OptionType.BOOLEAN,
        description: "Collapse DM section",
        default: false,
        hidden: true,
    },
    friendsSidebarGroupDms: {
        type: OptionType.BOOLEAN,
        description: "Show pinned group DMs in the friends sidebar.",
        default: true,
    },
    userBasedCategoryList: {
        type: OptionType.CUSTOM,
        default: {} as Record<string, Category[]>,
        description: "",
    },
});

function togglePinChannel(channelId: string): boolean {
    if (pinned.includes(channelId)) {
        pinned = pinned.filter(id => id !== channelId);
        void dataStore.set(STORE_KEY, pinned);
        return false;
    }
    pinned.push(channelId);
    void dataStore.set(STORE_KEY, pinned);
    return true;
}

function findDmChannelForUser(userId: string): string | undefined {
    const dm = stores.channels().find(ch => {
        if (Number(ch?.type) !== 1) return false;
        const ids: string[] = Array.isArray(ch.recipient_ids) ? ch.recipient_ids.map(String) : [];
        return ids.includes(userId);
    });
    return dm?.id ? String(dm.id) : undefined;
}

definePlugin({
    name: "PinDMs",
    description: "Allows you to pin private channels to the top of your DM list. To pin/unpin or re-order pins, right click DMs",
    tags: ["Friends", "Organisation"],
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "Syncxv", id: "549244932213309442" },
    ],
    settings,

    async start() {
        const saved = await dataStore.get<string[]>(STORE_KEY);
        if (Array.isArray(saved)) pinned = saved.filter(x => typeof x === "string");
        cleanups.push(
            ui.contextMenus.add("user-context", {
                icon: "icons/Pin.svg",
                id: "vc-pin-dm",
                label: "Pin DM",
                onClick(event) {
                    const ch = event.channelId ? stores.channel(event.channelId) : undefined;
                    const isPrivate = ch && Number(ch.type) === 1 && ch.recipient_ids?.includes(event.userId);
                    const targetId = (isPrivate ? event.channelId : undefined)
                        || (event.userId ? findDmChannelForUser(event.userId) : undefined);
                    if (!targetId) {
                        native.showToast?.("PinDMs: no DM channel found for this user.", "warning");
                        return;
                    }
                    const nowPinned = togglePinChannel(targetId);
                    const user = event.userId ? stores.user(event.userId) : undefined;
                    const name = user?.username || stores.channel(targetId)?.name || targetId;
                    native.showToast?.(
                        nowPinned
                            ? `Pinned DM ${name} (${pinned.length} total).`
                            : `Unpinned DM ${name} (${pinned.length} remaining).`,
                        "success",
                    );
                },
            }),
        );
        cleanups.push(ui.contextMenus.add("channel-context", {
            icon: "icons/Pin.svg",
            id: "vc-pin-gdm",
            label: "Pin Group DM",
            onClick(event) {
                const targetId = event.channelId;
                if (!targetId || Number(stores.channel(targetId)?.type) !== 3) return;
                const nowPinned = togglePinChannel(targetId);
                const name = stores.channel(targetId)?.name || targetId;
                native.showToast?.(
                    nowPinned
                        ? `Pinned Group DM ${name} (${pinned.length} total).`
                        : `Unpinned Group DM ${name} (${pinned.length} remaining).`,
                    "success",
                );
            },
        }));
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },

    commands: [
        {
            name: "pindm",
            description: "Pin, unpin, or list pinned DM channels",
            usage: "/pindm [pin|unpin|list] [channelId]",
            execute(ctx) {
                const sub = (ctx.args[0] || "list").toLowerCase();
                const chId = ctx.args[1] || ctx.channelId;
                if (sub === "pin") {
                    const type = Number(stores.channel(chId)?.type);
                    if (type !== 1 && type !== 3) return { reply: "Select a DM or group DM channel." };
                    if (!pinned.includes(chId)) {
                        pinned.push(chId);
                        void dataStore.set(STORE_KEY, pinned);
                    }
                    messages.sendBotMessage(ctx.channelId, `Pinned DM channel ${chId} (${pinned.length} total).`);
                } else if (sub === "unpin") {
                    pinned = pinned.filter(id => id !== chId);
                    void dataStore.set(STORE_KEY, pinned);
                    messages.sendBotMessage(ctx.channelId, `Unpinned DM channel ${chId} (${pinned.length} remaining).`);
                } else {
                    const list = pinned.map(id => {
                        const ch = stores.channel(id);
                        return ch?.name ? `#${ch.name} (${id})` : `<#${id}>`;
                    });
                    messages.sendBotMessage(ctx.channelId, list.length ? `Pinned DMs: ${list.join(", ")}` : "No pinned DMs.");
                }
                return { cancel: true };
            },
        },
    ],
});
