const { OptionType, definePlugin, definePluginSettings, ui } = equicord;

const settings = definePluginSettings({
    icons: {
        type: OptionType.BOOLEAN,
        description: "Always animate server icons, avatars, decor and more",
        default: true,
    },
    statusEmojis: {
        type: OptionType.BOOLEAN,
        description: "Always animate status emojis",
        default: true,
    },
    serverBanners: {
        type: OptionType.BOOLEAN,
        description: "Always animate server banners",
        default: true,
    },
    nameplates: {
        type: OptionType.BOOLEAN,
        description: "Always animate nameplates",
        default: true,
    },
    roleGradients: {
        type: OptionType.BOOLEAN,
        description: "Always animate role gradients",
        default: true,
    },
});

let removeSlot: (() => void) | null = null;

definePlugin({
    name: "AlwaysAnimate",
    description: "Animates anything that can be animated",
    tags: ["Appearance", "Fun"],
    authors: [{ name: "Fiery", id: "890228870559698955" }],
    settings,

    start() {
        removeSlot = ui.profileSections.add("always-animate", {
            label: "Always Animate",
            icons: settings.store.icons,
            serverBanners: settings.store.serverBanners,
        });
    },

    stop() {
        removeSlot?.();
        removeSlot = null;
    },
});
