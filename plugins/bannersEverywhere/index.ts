const { OptionType, definePlugin, definePluginSettings, ui } = equicord;

const settings = definePluginSettings({
    animate: {
        description: "Animate banners",
        type: OptionType.BOOLEAN,
        default: false,
    },
    preferNameplate: {
        description: "prefer nameplate over banner",
        type: OptionType.BOOLEAN,
        default: false,
    },
});

let removeSlot: (() => void) | null = null;

definePlugin({
    name: "BannersEverywhere",
    description: "Displays banners in the member list ",
    tags: ["Appearance", "Customisation"],
    authors: [
        { name: "lillith <3", id: "799319081723232267" },
        { name: "AutumnVN", id: "393694671383166998" },
    ],
    settings,

    start() {
        removeSlot = ui.memberList.add("banners-everywhere", {
            label: "Member List Banners",
            animate: settings.store.animate,
            preferNameplate: settings.store.preferNameplate,
        });
    },

    stop() {
        removeSlot?.();
        removeSlot = null;
    },
});
