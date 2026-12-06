const { OptionType, definePlugin, definePluginSettings, ui } = equicord;

const settings = definePluginSettings({
    noiseSuppression: {
        type: OptionType.BOOLEAN,
        description: "Noise Suppression",
        default: true,
    },
    echoCancellation: {
        type: OptionType.BOOLEAN,
        description: "Echo Cancellation",
        default: true,
    },
});

let removeMenu: (() => void) | null = null;

definePlugin({
    name: "VoiceMessages",
    description: "Allows you to send voice messages like on mobile. To do so, right click the upload button and click Send Voice Message",
    tags: ["Voice"],
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "Vap0r1ze", id: "454072114492866560" },
        { name: "Nickyux", id: "427146305651998721" },
    ],
    settings,

    start() {
        removeMenu = ui.contextMenus.add("channel-attach", { id: "vc-send-vmsg", label: "Send Voice Message" });
    },

    stop() {
        removeMenu?.();
        removeMenu = null;
    },
});
