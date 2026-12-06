const { OptionType, definePlugin, definePluginSettings, ui } = equicord;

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
});

let removeBtn: (() => void) | null = null;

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
        removeBtn = ui.headerBar.add("sidebar-chat", { label: "Sidebar Chat" });
    },

    stop() {
        removeBtn?.();
        removeBtn = null;
    },
});
