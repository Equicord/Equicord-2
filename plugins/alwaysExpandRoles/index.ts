const { OptionType, definePlugin, definePluginSettings, ui } = equicord;

const settings = definePluginSettings({
    hideArrow: {
        type: OptionType.BOOLEAN,
        default: false,
        description: "Hide Arrow",
        restartNeeded: true,
    },
});

let removeSlot: (() => void) | null = null;

definePlugin({
    name: "AlwaysExpandRoles",
    description: "Always expands the role list in profile popouts",
    tags: ["Appearance", "Roles"],
    authors: [{ name: "Chloe", id: "1084592643784331324" }],
    settings,

    start() {
        removeSlot = ui.profileSections.add("always-expand-roles", {
            label: "Always Expand Roles",
            hideArrow: settings.store.hideArrow,
        });
    },

    stop() {
        removeSlot?.();
        removeSlot = null;
    },
});
