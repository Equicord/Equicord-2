const { OptionType, definePlugin, definePluginSettings, ui } = equicord;

const settings = definePluginSettings({
    prioritizeServerProfile: {
        type: OptionType.BOOLEAN,
        description: "Prioritize Server Profile when left clicking your account panel",
        default: false,
    },
});

const cleanups: (() => void)[] = [];

definePlugin({
    name: "AccountPanelServerProfile",
    description: "Right click your account panel in the bottom left to view your profile in the current server",
    tags: ["Appearance", "Servers"],
    authors: [
        { name: "Nuckyz", id: "235834946571337729" },
        { name: "Relitrix", id: "423165393901715456" },
    ],
    settings,

    start() {
        cleanups.push(
            ui.userArea.add("account-panel-server-profile", {
                label: "Server Profile",
                prioritizeServerProfile: settings.store.prioritizeServerProfile,
            }),
            ui.contextMenus.add("account", { id: "vc-view-server-profile", label: "View Server Profile" }),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },
});
