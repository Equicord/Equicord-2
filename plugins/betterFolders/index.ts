const { OptionType, definePlugin, definePluginSettings, ui, stores, userSettings, native } = equicord;

const FolderIconDisplay = {
    Never: 0,
    Always: 1,
    MoreThanOneFolderExpanded: 2,
} as const;

const settings = definePluginSettings({
    sidebar: {
        type: OptionType.BOOLEAN,
        description: "Display servers from folder on dedicated sidebar",
        restartNeeded: true,
        default: true,
    },
    sidebarAnim: {
        type: OptionType.BOOLEAN,
        description: "Animate opening the folder sidebar",
        default: true,
    },
    closeAllFolders: {
        type: OptionType.BOOLEAN,
        description: "Close all folders when selecting a server not in a folder",
        default: false,
    },
    closeAllHomeButton: {
        type: OptionType.BOOLEAN,
        description: "Close all folders when clicking on the home button",
        restartNeeded: true,
        default: false,
    },
    closeOthers: {
        type: OptionType.BOOLEAN,
        description: "Close other folders when opening a folder",
        default: false,
    },
    closeServerFolder: {
        type: OptionType.BOOLEAN,
        description: "Close folder when selecting a server in that folder",
        default: false,
    },
    forceOpen: {
        type: OptionType.BOOLEAN,
        description: "Force a folder to open when switching to a server of that folder",
        default: false,
    },
    keepIcons: {
        type: OptionType.BOOLEAN,
        description: "Keep showing guild icons in the primary guild bar folder when it's open in the BetterFolders sidebar",
        restartNeeded: true,
        default: false,
    },
    showFolderIcon: {
        type: OptionType.SELECT,
        description: "Show the folder icon above the folder guilds in the BetterFolders sidebar",
        options: [
            { label: "Never", value: FolderIconDisplay.Never },
            { label: "Always", value: FolderIconDisplay.Always, default: true },
            { label: "When more than one folder is expanded", value: FolderIconDisplay.MoreThanOneFolderExpanded },
        ],
        restartNeeded: true,
    },
});

let removeSlot: (() => void) | null = null;

definePlugin({
    name: "BetterFolders",
    description: "Shows server folders on dedicated sidebar and adds folder related improvements",
    tags: ["Organisation", "Servers", "Appearance"],
    authors: [
        { name: "Juby210", id: "324622488644616195" },
        { name: "AutumnVN", id: "393694671383166998" },
        { name: "Nuckyz", id: "235834946571337729" },
    ],
    settings,

    start() {
        removeSlot = ui.serverList.add("better-folders", {
            icon: "icons/Folder.svg",
            label: "Folders",
            sidebar: settings.store.sidebar,
            onClick() {
                const rawFolders = userSettings.get<any[]>("guild_folders", []);
                const namedFolders = Array.isArray(rawFolders)
                    ? rawFolders.filter(f => f && (f.id != null || (Array.isArray(f.guild_ids) && f.guild_ids.length > 1)))
                    : [];
                const guildCount = stores.guilds().length;
                const folderSummary = namedFolders.length
                    ? namedFolders.slice(0, 12).map((f, i) => {
                        const count = Array.isArray(f.guild_ids) ? f.guild_ids.length : 0;
                        return `• ${f.name || `Folder #${i + 1}`} (${count} server${count === 1 ? "" : "s"})`;
                    }).join("\n")
                    : `No server folders detected across ${guildCount} cached server(s).`;

                ui.modals.confirm({
                    title: "Better Folders",
                    body: [
                        `Dedicated Sidebar: ${settings.store.sidebar ? "Enabled" : "Disabled"}`,
                        `Close Others: ${settings.store.closeOthers ? "On" : "Off"} | Force Open: ${settings.store.forceOpen ? "On" : "Off"}`,
                        `\nFolders (${namedFolders.length}):\n${folderSummary}`,
                    ].join("\n"),
                    confirmText: settings.store.sidebar ? "Disable Sidebar" : "Enable Sidebar",
                    onConfirm() {
                        settings.store.sidebar = !settings.store.sidebar;
                        ui.serverList.update("better-folders", {
                            sidebar: settings.store.sidebar,
                            tooltip: settings.store.sidebar ? "Folder sidebar enabled" : "Folder sidebar disabled",
                        });
                        native.showToast?.(
                            `BetterFolders sidebar ${settings.store.sidebar ? "enabled" : "disabled"}.`,
                            "info",
                        );
                    },
                });
            },
        });
    },

    stop() {
        removeSlot?.();
        removeSlot = null;
    },
});
