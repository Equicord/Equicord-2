const { OptionType, definePlugin, definePluginSettings, ui, native } = equicord;

const settings = definePluginSettings({
    detachUserArea: {
        type: OptionType.BOOLEAN,
        description: "Detach the user area so it can be moved freely when it is not collapsed.",
        default: false,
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
    },
    channelListCollapsed: {
        type: OptionType.BOOLEAN,
        description: "Persist the channel list as collapsed.",
        default: false,
        hidden: true,
    },
    membersListCollapsed: {
        type: OptionType.BOOLEAN,
        description: "Persist the members list as collapsed.",
        default: false,
        hidden: true,
    },
    chatButtonsCollapsed: {
        type: OptionType.BOOLEAN,
        description: "Persist the message button row as collapsed.",
        default: false,
        hidden: true,
    },
    titleBarCollapsed: {
        type: OptionType.BOOLEAN,
        description: "Persist the title bar as collapsed.",
        default: false,
        hidden: true,
    },
    headerBarCollapsed: {
        type: OptionType.BOOLEAN,
        description: "Persist the header bar as collapsed.",
        default: false,
        hidden: true,
    },
    userAreaCollapsed: {
        type: OptionType.BOOLEAN,
        description: "Persist the user area as collapsed.",
        default: false,
        hidden: true,
    },
});

let removeBtn: (() => void) | null = null;

definePlugin({
    name: "CollapsibleUI",
    description: "Native collapsible channel, member, chat button, and user area surfaces.",
    tags: ["Appearance", "Customisation", "Chat", "Servers"],
    authors: [{ name: "Benjii", id: "463702169443368970" }],
    settings,

    start() {
        removeBtn = ui.headerBar.add("collapsible-ui", {
            icon: "icons/PanelClosed.svg",
            label: "Collapsible Panels",
            onClick() {
                const s = settings.store;
                const anyCollapsed =
                    s.guildBarCollapsed ||
                    s.channelListCollapsed ||
                    s.membersListCollapsed ||
                    s.chatButtonsCollapsed ||
                    s.titleBarCollapsed ||
                    s.headerBarCollapsed ||
                    s.userAreaCollapsed;

                const statusLines = [
                    `Guild Bar: ${s.guildBarCollapsed ? "Collapsed" : "Expanded"}`,
                    `Channel List: ${s.channelListCollapsed ? "Collapsed" : "Expanded"}`,
                    `Members List: ${s.membersListCollapsed ? "Collapsed" : "Expanded"}`,
                    `Chat Buttons: ${s.chatButtonsCollapsed ? "Collapsed" : "Expanded"}`,
                    `Title Bar: ${s.titleBarCollapsed ? "Collapsed" : "Expanded"}`,
                    `Header Bar: ${s.headerBarCollapsed ? "Collapsed" : "Expanded"}`,
                    `User Area: ${s.userAreaCollapsed ? "Collapsed" : "Expanded"}${s.detachUserArea ? " (Detached)" : ""}`,
                ];

                ui.modals.confirm({
                    title: "Collapsible Panels",
                    body: statusLines.join("\n"),
                    confirmText: anyCollapsed ? "Expand All Panels" : "Collapse Sidebars",
                    onConfirm() {
                        if (anyCollapsed) {
                            s.guildBarCollapsed = false;
                            s.channelListCollapsed = false;
                            s.membersListCollapsed = false;
                            s.chatButtonsCollapsed = false;
                            s.titleBarCollapsed = false;
                            s.headerBarCollapsed = false;
                            s.userAreaCollapsed = false;
                            native.showToast?.("CollapsibleUI: expanded all panels.", "info");
                        } else {
                            s.channelListCollapsed = true;
                            s.membersListCollapsed = true;
                            native.showToast?.("CollapsibleUI: collapsed channel & member sidebars.", "info");
                        }
                    },
                });
            },
        });
    },

    stop() {
        removeBtn?.();
        removeBtn = null;
    },
});
