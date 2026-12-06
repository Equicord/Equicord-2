const { OptionType, definePlugin, definePluginSettings, ui } = equicord;

const settings = definePluginSettings({
    showFullUrl: {
        description: "Show the full URL of the image instead of just the file name. Always enabled for GIFs because they usually have no meaningful file name",
        type: OptionType.BOOLEAN,
        default: false,
    },
});

let removeSlot: (() => void) | null = null;

definePlugin({
    name: "ImageFilename",
    description: "Display the file name of images & GIFs as a tooltip when hovering over them",
    tags: ["Media", "Utility"],
    authors: [{ name: "V", id: "343383572805058560" }],
    settings,

    start() {
        removeSlot = ui.messageAccessories.add("image-filename", {
            label: "Image Filename Tooltip",
            showFullUrl: settings.store.showFullUrl,
        });
    },

    stop() {
        removeSlot?.();
        removeSlot = null;
    },
});
