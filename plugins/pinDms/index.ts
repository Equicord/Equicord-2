const { OptionType, definePlugin, definePluginSettings, dataStore, ui, stores, messages } = equicord;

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
            ui.contextMenus.add("user-context", { id: "vc-pin-dm", label: "Pin DM" }),
            ui.contextMenus.add("gdm-context", { id: "vc-pin-gdm", label: "Pin Group DM" }),
        );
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
