const { OptionType, definePlugin, definePluginSettings, ui, stores, native } = equicord;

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
        removeBtn = ui.headerBar.add("sidebar-chat", {
            label: "Sidebar Chat",
            onClick(event) {
                const pinned: string[] = Array.isArray(settings.store.persistedPopoutWindowIds)
                    ? settings.store.persistedPopoutWindowIds.map(String)
                    : [];
                if (event.channelId) {
                    const ch = stores.channel(event.channelId);
                    const chLabel = ch?.name ? `#${ch.name}` : event.channelId;
                    const isPinned = pinned.includes(event.channelId);
                    const recent = stores.messages(event.channelId, 8);
                    const previewLines = recent.length
                        ? recent.map(m => {
                            const author = m?.author?.global_name || m?.author?.username || "Unknown";
                            const content = String(m?.content || "(attachment/embed)").slice(0, 90);
                            return `• ${author}: ${content}`;
                        })
                        : ["(No cached messages in this channel yet)"];
                    const pinnedSummary = pinned.length
                        ? `\n\nPinned sidebar channels (${pinned.length}): ${pinned.map(id => {
                            const c = stores.channel(id);
                            return c?.name ? `#${c.name}` : id;
                        }).join(", ")}`
                        : "";
                    ui.modals.confirm({
                        title: `Sidebar Chat — ${chLabel}`,
                        body: `${previewLines.join("\n")}${pinnedSummary}`,
                        confirmText: isPinned ? "Remove from Sidebar" : "Pin to Sidebar",
                        onConfirm() {
                            const next = isPinned
                                ? pinned.filter(id => id !== event.channelId)
                                : [...pinned, event.channelId!];
                            settings.store.persistedPopoutWindowIds = next;
                            native.showToast?.(
                                isPinned
                                    ? `SidebarChat: removed ${chLabel} from sidebar.`
                                    : `SidebarChat: pinned ${chLabel} to sidebar.`,
                                "success",
                            );
                        },
                    });
                    return;
                }
                if (pinned.length) {
                    const lines = pinned.map(id => {
                        const c = stores.channel(id);
                        return `• ${c?.name ? `#${c.name}` : id} (${id})`;
                    });
                    ui.modals.confirm({
                        title: `Pinned Sidebar Channels (${pinned.length})`,
                        body: lines.join("\n"),
                        confirmText: "Clear Pinned Channels",
                        onConfirm() {
                            settings.store.persistedPopoutWindowIds = [];
                            native.showToast?.("SidebarChat: cleared pinned sidebar channels.", "info");
                        },
                    });
                } else {
                    settings.store.persistSidebar = !settings.store.persistSidebar;
                    native.showToast?.(
                        `SidebarChat: persist sidebar ${settings.store.persistSidebar ? "enabled" : "disabled"}.`,
                        "info",
                    );
                }
            },
        });
    },

    stop() {
        removeBtn?.();
        removeBtn = null;
    },
});
