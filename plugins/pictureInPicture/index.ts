const { OptionType, definePlugin, definePluginSettings, ui } = equicord;

const settings = definePluginSettings({
    loop: {
        description: "Whether to make the PiP video loop or not",
        type: OptionType.BOOLEAN,
        default: true,
        restartNeeded: false,
    },
});

let removeSlot: (() => void) | null = null;

definePlugin({
    name: "PictureInPicture",
    description: "Adds picture in picture to videos (next to the Download button)",
    tags: ["Media", "Utility"],
    authors: [{ name: "Lumap", id: "585278686291427338" }],
    settings,

    start() {
        removeSlot = ui.messagePopover.add("picture-in-picture", {
            label: "Picture in Picture",
            loop: settings.store.loop,
        });
    },

    stop() {
        removeSlot?.();
        removeSlot = null;
    },
});
