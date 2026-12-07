const { OptionType, definePlugin, definePluginSettings, ui, native } = equicord;

const PANEL_ORDER = [
    { id: "guildBar", label: "Guild Bar", key: "guildBarCollapsed" },
    { id: "channelList", label: "Channel List", key: "channelListCollapsed" },
    { id: "membersList", label: "Members List", key: "membersListCollapsed" },
    { id: "chatButtons", label: "Message Buttons", key: "chatButtonsCollapsed" },
    { id: "titleBar", label: "Title Bar", key: "titleBarCollapsed" },
    { id: "headerBar", label: "Header Bar", key: "headerBarCollapsed" },
    { id: "userArea", label: "User Area", key: "userAreaCollapsed" },
] as const;

let removeBtn: (() => void) | null = null;

function hasAnyCollapsed(): boolean {
    const s = settings.store;
    return (
        s.guildBarCollapsed ||
        s.channelListCollapsed ||
        s.membersListCollapsed ||
        s.chatButtonsCollapsed ||
        s.titleBarCollapsed ||
        s.headerBarCollapsed ||
        s.userAreaCollapsed
    );
}

function syncToolbarButton(): void {
    const anyCollapsed = hasAnyCollapsed();
    const collapsedCount = PANEL_ORDER.filter(p => settings.store[p.key]).length;
    ui.headerBar.update("collapsible-ui", {
        icon: anyCollapsed ? "icons/PanelClosed.svg" : "icons/PanelOpen.svg",
        tooltip: anyCollapsed
            ? `Collapsible UI (${collapsedCount} panel${collapsedCount === 1 ? "" : "s"} collapsed)`
            : "Collapsible UI",
        active: anyCollapsed,
        color: anyCollapsed ? "brand" : "default",
    });
}

const settings = definePluginSettings({
    detachUserArea: {
        type: OptionType.BOOLEAN,
        description: "Detach the user area so it can be moved freely when it is not collapsed.",
        default: false,
        onChange: () => syncToolbarButton(),
    },
    detachedUserAreaX: {
        type: OptionType.NUMBER,
        description: "Persist the detached user area x position.",
        default: -1,
        hidden: true,
    },
    detachedUserAreaY: {
        type: OptionType.NUMBER,
        description: "Persist the detached user area y position.",
        default: -1,
        hidden: true,
    },
    guildBarCollapsed: {
        type: OptionType.BOOLEAN,
        description: "Persist the guild bar as collapsed.",
        default: false,
        hidden: true,
        onChange: () => syncToolbarButton(),
    },
    channelListCollapsed: {
        type: OptionType.BOOLEAN,
        description: "Persist the channel list as collapsed.",
        default: false,
        hidden: true,
        onChange: () => syncToolbarButton(),
    },
    membersListCollapsed: {
        type: OptionType.BOOLEAN,
        description: "Persist the members list as collapsed.",
        default: false,
        hidden: true,
        onChange: () => syncToolbarButton(),
    },
    chatButtonsCollapsed: {
        type: OptionType.BOOLEAN,
        description: "Persist the message button row as collapsed.",
        default: false,
        hidden: true,
        onChange: () => syncToolbarButton(),
    },
    titleBarCollapsed: {
        type: OptionType.BOOLEAN,
        description: "Persist the title bar as collapsed.",
        default: false,
        hidden: true,
        onChange: () => syncToolbarButton(),
    },
    headerBarCollapsed: {
        type: OptionType.BOOLEAN,
        description: "Persist the header bar as collapsed.",
        default: false,
        hidden: true,
        onChange: () => syncToolbarButton(),
    },
    userAreaCollapsed: {
        type: OptionType.BOOLEAN,
        description: "Persist the user area as collapsed.",
        default: false,
        hidden: true,
        onChange: () => syncToolbarButton(),
    },
});

definePlugin({
    name: "CollapsibleUI",
    description: "Native collapsible channel, member, chat button, and user area surfaces.",
    tags: ["Appearance", "Customisation", "Chat", "Servers"],
    authors: [{ name: "Benjii", id: "463702169443368970" }],
    settings,

    start() {
        const anyCollapsed = hasAnyCollapsed();
        removeBtn = ui.headerBar.add("collapsible-ui", {
            icon: anyCollapsed ? "icons/PanelClosed.svg" : "icons/PanelOpen.svg",
            tooltip: "Collapsible UI",
            active: anyCollapsed,
            color: anyCollapsed ? "brand" : "default",
            onClick() {
                const s = settings.store;
                const currentlyCollapsed = hasAnyCollapsed();
                const statusLines = PANEL_ORDER.map(panel => {
                    const collapsed = s[panel.key];
                    const suffix = panel.id === "userArea" && s.detachUserArea && !collapsed ? " (Detached)" : "";
                    return `${panel.label}: ${collapsed ? "Collapsed" : "Expanded"}${suffix}`;
                });

                ui.modals.confirm({
                    title: "Collapsible UI",
                    body: statusLines.join("\n"),
                    confirmText: currentlyCollapsed ? "Expand All Panels" : "Collapse Sidebars",
                    onConfirm() {
                        if (currentlyCollapsed) {
                            for (const panel of PANEL_ORDER) {
                                s[panel.key] = false;
                            }
                            syncToolbarButton();
                            native.showToast?.("CollapsibleUI: expanded all panels.", "info");
                        } else {
                            s.channelListCollapsed = true;
                            s.membersListCollapsed = true;
                            syncToolbarButton();
                            native.showToast?.("CollapsibleUI: collapsed channel & member sidebars.", "info");
                        }
                    },
                });
            },
        });
        syncToolbarButton();
    },

    stop() {
        removeBtn?.();
        removeBtn = null;
    },
});
