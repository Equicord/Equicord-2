const { OptionType, definePlugin, definePluginSettings } = equicord;

const settings = definePluginSettings({
    volume: {
        type: OptionType.SLIDER,
        description: "The volume % to set for spotify embeds. Anything above 10% is veeeery loud",
        markers: [0, 10, 20, 30, 40, 50, 60, 70, 80, 90, 100],
        default: 10,
    },
});

definePlugin({
    name: "FixSpotifyEmbeds",
    description: "Fixes spotify embeds being incredibly loud by letting you customise the volume",
    tags: ["Media", "Customisation"],
    authors: [{ name: "V", id: "343383572805058560" }],
    settings,
});
