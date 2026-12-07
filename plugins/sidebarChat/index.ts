const { OptionType, RestAPI, definePlugin, definePluginSettings, ui, stores, native } = equicord;

const settings = definePluginSettings({
    persistSidebar: {
        type: OptionType.BOOLEAN,
        description: "Keep the sidebar chat open across Discord restarts",
        default: true,
        onChange(value: boolean) {
            if (!value) settings.store.sidebarChannelId = "";
            else if (activeChannelId) settings.store.sidebarChannelId = activeChannelId;
        },
    },
    persistPopoutWindows: {
        type: OptionType.BOOLEAN,
        description: "Restore open popout chats after Discord restarts.",
        default: true,
        onChange(value: boolean) {
            if (!value) settings.store.persistedPopoutWindowIds = [];
        },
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
let previousChannelId = "";
let sidebarMessages: Record<string, any>[] = [];
let request = 0;

function getChannelTitle(channelId: string): string {
    const channel = stores.channel(channelId);
    if (!channel) return "Chat";
    if (channel.type === 1 || channel.type === 3) {
        if (channel.name) return String(channel.name);
        const recipients: any[] = Array.isArray(channel.recipients) ? channel.recipients : [];
        const firstId = String(recipients[0]?.id ?? channel.recipient_ids?.[0] ?? "");
        if (firstId) {
            const rel = stores.relationship(firstId);
            const user = stores.user(firstId) ?? recipients[0];
            return rel?.nickname || user?.global_name || user?.username || "DM";
        }
        return "DM";
    }
    return String(channel.name || "Chat");
}

function panel(): Equicord.UiNode | undefined {
    if (!activeChannelId) return undefined;
    const name = getChannelTitle(activeChannelId);
    const controls: Equicord.UiNode[] = [
        { type: "button", id: "open-sidebar-channel", label: "Open Channel", icon: "icons/WindowLaunch.svg", variant: "secondary", size: "small", action: "open" },
    ];
    if (previousChannelId && previousChannelId !== activeChannelId) {
        controls.push({
            type: "button",
            id: "previous-sidebar-channel",
            label: "Previous",
            icon: "icons/ArrowsLeftRight.svg",
            variant: "secondary",
            size: "small",
            action: "previous",
        });
    }
    controls.push({
        type: "button",
        id: "close-sidebar",
        label: "Close",
        icon: "icons/XSmall.svg",
        variant: "danger_secondary",
        size: "small",
        action: "close",
    });

    return {
        type: "card",
        padding: 6,
        children: [
            { type: "heading", title: name },
            ...(sidebarMessages.length
                ? sidebarMessages.map(message => ({
                    type: "text" as const,
                    text: `${message.author?.global_name || message.author?.username || "Unknown"}: ${String(message.content || "[Attachment]").slice(0, 160)}`,
                }))
                : [{ type: "text" as const, text: "No recent messages.", color: "muted" as const }]),
            { type: "row", gap: 6, children: controls },
        ],
    };
}

function renderPanel() {
    const active = Boolean(activeChannelId);
    ui.headerBar.update(BUTTON_ID, {
        icon: active ? "icons/PanelClosed.svg" : "icons/PanelOpen.svg",
        tooltip: active ? `Sidebar Chat: ${getChannelTitle(activeChannelId)}` : "Open Sidebar Chat",
        active,
        color: active ? "brand" : "default",
        node: panel(),
    });
}

async function openSidebar(channelId: string) {
    const id = ++request;
    if (activeChannelId && activeChannelId !== channelId) {
        previousChannelId = activeChannelId;
    }
    activeChannelId = channelId;
    if (settings.store.persistSidebar) settings.store.sidebarChannelId = channelId;
    sidebarMessages = stores.messages(channelId, 8).slice().reverse();
    renderPanel();
    try {
        const response = await RestAPI.get<Record<string, any>[]>({ url: `/channels/${channelId}/messages`, query: { limit: 8 } });
        if (id !== request) return;
        sidebarMessages = Array.isArray(response.body) ? response.body.slice().reverse() : [];
        renderPanel();
    } catch (error) {
        if (id === request && !sidebarMessages.length) native.showToast?.(`Could not load sidebar chat: ${String(error)}`, "warning");
    }
}

async function openSidebarForUser(userId: string) {
    const existing = stores.channels().find(ch => {
        if (ch?.type !== 1) return false;
        const recipients: any[] = Array.isArray(ch.recipients) ? ch.recipients : [];
        const recipientIds: string[] = Array.isArray(ch.recipient_ids) ? ch.recipient_ids.map(String) : [];
        return recipientIds.includes(userId) || recipients.some(r => String(r?.id) === userId);
    });
    if (existing?.id) {
        await openSidebar(String(existing.id));
        return;
    }
    try {
        const res = await RestAPI.post<{ id?: string; }>({
            url: "/users/@me/channels",
            body: { recipient_id: userId },
        });
        if (res.body?.id) await openSidebar(String(res.body.id));
    } catch {
        native.showToast?.("SidebarChat: could not open DM channel for user.", "warning");
    }
}

function closeSidebar() {
    request++;
    if (activeChannelId) previousChannelId = activeChannelId;
    activeChannelId = "";
    settings.store.sidebarChannelId = "";
    sidebarMessages = [];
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
                active: false,
                color: "default",
                onClick({ action, channelId }) {
                    if (action === "close") closeSidebar();
                    else if (action === "previous" && previousChannelId) {
                        void openSidebar(previousChannelId);
                    } else if (action === "open" && activeChannelId) {
                        const guild = stores.channel(activeChannelId)?.guild_id ?? "@me";
                        native.openExternal?.(`discord://-/channels/${guild}/${activeChannelId}`);
                    } else if (channelId) {
                        if (activeChannelId === channelId) closeSidebar();
                        else void openSidebar(channelId);
                    } else if (previousChannelId) {
                        void openSidebar(previousChannelId);
                    }
                },
            }),
            ui.contextMenus.add("user-context", {
                id: `${BUTTON_ID}-user`,
                icon: "icons/PanelOpen.svg",
                label: "Open Sidebar Chat",
                onClick({ userId }) {
                    const meId = stores.me()?.id;
                    if (userId && userId !== meId) void openSidebarForUser(userId);
                },
            }),
            ...(["channel-context", "thread-context", "gdm-context"] as const).map(navId =>
                ui.contextMenus.add(navId, {
                    id: `${BUTTON_ID}-${navId}`,
                    icon: "icons/PanelOpen.svg",
                    label: "Open Sidebar Chat",
                    onClick({ channelId }) {
                        if (channelId) void openSidebar(channelId);
                    },
                }),
            ),
        );
        if (settings.store.persistSidebar && settings.store.sidebarChannelId) void openSidebar(settings.store.sidebarChannelId);
    },

    stop() {
        request++;
        activeChannelId = "";
        previousChannelId = "";
        sidebarMessages = [];
        cleanups.splice(0).forEach(remove => remove());
    },

    gateway: {
        MESSAGE_CREATE(message) {
            if (message.channel_id !== activeChannelId) return;
            sidebarMessages = [...sidebarMessages, message].slice(-8);
            renderPanel();
        },
        MESSAGE_UPDATE(message) {
            if (message.channel_id !== activeChannelId) return;
            sidebarMessages = sidebarMessages.map(entry => entry.id === message.id ? { ...entry, ...message } : entry);
            renderPanel();
        },
        MESSAGE_DELETE(message) {
            if (message.channel_id !== activeChannelId) return;
            sidebarMessages = sidebarMessages.filter(entry => entry.id !== message.id);
            renderPanel();
        },
        MESSAGE_DELETE_BULK(data) {
            if (data.channel_id !== activeChannelId || !Array.isArray(data.ids)) return;
            const removed = new Set(data.ids.map(String));
            sidebarMessages = sidebarMessages.filter(entry => !removed.has(String(entry.id)));
            renderPanel();
        },
    },
});
