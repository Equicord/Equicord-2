const { OptionType, definePlugin, definePluginSettings, native } = equicord;

const settings = definePluginSettings({
    richPresenceTagging: {
        type: OptionType.SELECT,
        description: "When should clips be tagged with the current Rich Presence?",
        options: [
            { label: "Always", value: "always" },
            { label: "Only when beginning or end of activity name matches", value: "whenMatched", default: true },
            { label: "Never", value: "never" },
        ],
    },
    clipsLink: {
        type: OptionType.COMPONENT,
        description: "Change FPS and duration options in Clips settings",
        render(): Equicord.UiNode {
            return {
                type: "button",
                id: "clips-settings-link",
                label: "Change FPS and duration options in Clips settings!",
                action: "open-clips",
            };
        },
        onAction(action: string) {
            if (action === "open-clips") {
                native.showToast?.("Open Discord Settings -> Clips to adjust FPS and duration.");
            }
        },
    },
});

definePlugin({
    name: "ClipsEnhancements",
    description: "Add more Clip FPS and duration options, custom clip length, RPC tagging and more",
    tags: ["Activity", "Media", "Utility"],
    authors: [
        { name: "niko", id: "341377368075796483" },
        { name: "Joona", id: "297410829589020673" },
        { name: "Key", id: "1230319937155760131" },
    ],
    settings,
});
