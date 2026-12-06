const { OptionType, definePlugin, definePluginSettings } = equicord;

const settings = definePluginSettings({
    inlineVideo: {
        description: "Play videos without carousel modal",
        type: OptionType.BOOLEAN,
        default: true,
        restartNeeded: true,
    },
});

definePlugin({
    name: "NoMosaic",
    description: "Removes Discord image mosaic",
    tags: ["Media", "Appearance", "Chat"],
    authors: [{ name: "AutumnVN", id: "393694671383166998" }],
    settings,
});
