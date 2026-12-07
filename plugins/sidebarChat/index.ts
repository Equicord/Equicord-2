const { OptionType, RestAPI, definePlugin, definePluginSettings, ui, stores, native } = equicord;

const settings = definePluginSettings({
    persistSidebar: {
        type: OptionType.BOOLEAN,
        description: "Keep the sidebar chat open across Discord restarts",
        default: true,
    },
    persistPopoutWindows: {
        type: OptionType.BOOLEAN,
        description: "Restore open popout chats after Discord restarts.",
        default: true,
    },
    persistedPopoutWindowIds: {
        type: OptionType.CUSTOM,
        description: "Persisted popout chat channel IDs.",
        default: [] as string[],
        hidden: true,
    },
    popoutAlwaysOnTop: {
        type: OptionType.BOOLEAN,
        description: "Keep popout chat windows above all others.",
        default: true,
    },
    sidebarChannelId: {
        type: OptionType.STRING,
        default: "",
        hidden: true,
    },
});

const BUTTON_ID = "sidebar-chat";
const cleanups: (() => void)[] = [];
let activeChannelId = "";
let messages: Record<string, any>[] = [];
let request = 0;

function panel(): Equicord.UiNode | null {
    if (!activeChannelId) return null;
    const name = stores.channel(activeChannelId)?.name ?? "Direct Messages";
    return {
        type: "card",
        padding: 6,
        children: [
            { type: "heading", title: name },
            ...messages.map(message => ({
                type: "text" as const,
                text: `${message.author?.global_name || message.author?.username || "Unknown"}: ${String(message.content || "[Attachment]").slice(0, 160)}`,
            })),
            { type: "row", children: [
                { type: "button", id: "open-sidebar-channel", label: "Open Channel", action: "open" },
                { type: "button", id: "close-sidebar", label: "Close", action: "close" },
            ] },
        ],
    };
}

function renderPanel() {
    ui.headerBar.update(BUTTON_ID, { node: panel(), active: Boolean(activeChannelId) });
}

async function openSidebar(channelId: string) {
    const id = ++request;
    activeChannelId = channelId;
    if (settings.store.persistSidebar) settings.store.sidebarChannelId = channelId;
    messages = stores.messages(channelId, 6).slice().reverse();
    renderPanel();
    try {
        const response = await RestAPI.get<Record<string, any>[]>({ url: `/channels/${channelId}/messages`, query: { limit: 6 } });
        if (id !== request) return;
        messages = response.body.slice().reverse();
        renderPanel();
    } catch (error) {
        if (id === request && !messages.length) native.showToast?.(`Could not load sidebar chat: ${String(error)}`, "warning");
    }
}

function closeSidebar() {
    request++;
    activeChannelId = "";
    settings.store.sidebarChannelId = "";
    messages = [];
    renderPanel();
}

definePlugin({
    name: "SidebarChat",
    description: "Open a channel or DM as a sidebar or a popout.",
    tags: ["Appearance", "Chat", "Servers"],
    authors: [
        { name: "Joona", id: "297410829589020673" },
        { name: "justjxke", id: "852558183087472640" },
    ],
    settings,

    start() {
        cleanups.push(
            ui.headerBar.add(BUTTON_ID, {
                icon: "icons/PanelOpen.svg",
                tooltip: "Open Sidebar Chat",
                onClick({ action, channelId }) {
                    if (action === "close") closeSidebar();
                    else if (action === "open" && activeChannelId) {
                        const guild = stores.channel(activeChannelId)?.guild_id ?? "@me";
                        native.openExternal?.(`discord://-/channels/${guild}/${activeChannelId}`);
                    } else if (channelId) {
                        void openSidebar(channelId);
                    }
                },
            }),
            ui.contextMenus.add("channel-context", {
                id: BUTTON_ID,
                icon: "icons/PanelOpen.svg",
                label: "Open Sidebar Chat",
                onClick({ channelId }) {
                    if (channelId) void openSidebar(channelId);
                },
            }),
        );
        if (settings.store.persistSidebar && settings.store.sidebarChannelId) void openSidebar(settings.store.sidebarChannelId);
    },

    stop() {
        request++;
        activeChannelId = "";
        messages = [];
        cleanups.splice(0).forEach(remove => remove());
    },

    gateway: {
        MESSAGE_CREATE(message) {
            if (message.channel_id !== activeChannelId) return;
            messages = [...messages, message].slice(-6);
            renderPanel();
        },
        MESSAGE_UPDATE(message) {
            if (message.channel_id !== activeChannelId) return;
            messages = messages.map(entry => entry.id === message.id ? { ...entry, ...message } : entry);
            renderPanel();
        },
        MESSAGE_DELETE(message) {
            if (message.channel_id !== activeChannelId) return;
            messages = messages.filter(entry => entry.id !== message.id);
            renderPanel();
        },
    },
});
