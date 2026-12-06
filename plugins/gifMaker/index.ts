const { OptionType, definePlugin, definePluginSettings, ui } = equicord;

const settings = definePluginSettings({
    lastWidth: {
        type: OptionType.NUMBER,
        default: 480,
        hidden: true,
        description: "",
    },
    lastHeight: {
        type: OptionType.NUMBER,
        default: 480,
        hidden: true,
        description: "",
    },
    lastCaptionMode: {
        type: OptionType.STRING,
        default: "none",
        hidden: true,
        description: "",
    },
    lastCaptionText: {
        type: OptionType.STRING,
        default: "",
        hidden: true,
        description: "",
    },
    lastCaptionSize: {
        type: OptionType.NUMBER,
        default: 36,
        hidden: true,
        description: "",
    },
    lastFontFamily: {
        type: OptionType.STRING,
        default: "Impact",
        hidden: true,
        description: "",
    },
    lastBubbleTipBase: {
        type: OptionType.NUMBER,
        default: 0.5,
        hidden: true,
        description: "",
    },
    maxWidth: {
        type: OptionType.NUMBER,
        default: 1024,
        description: "Maximum auto-fit width.",
    },
    maxHeight: {
        type: OptionType.NUMBER,
        default: 576,
        description: "Maximum auto-fit height.",
    },
});

const cleanups: Array<() => void> = [];

definePlugin({
    name: "GifMaker",
    description: "Create and caption GIFs from any media in chat or the GIF picker.",
    tags: ["Emotes", "Media"],
    authors: [
        { name: "Leon135", id: "309275452231385088" },
        { name: "Benjii", id: "463702169443368970" },
    ],
    settings,

    start() {
        cleanups.push(
            ui.contextMenus.add("message", { id: "vc-gifmaker", label: "Make GIF" }),
            ui.contextMenus.add("image-context", { id: "vc-gifmaker", label: "Make GIF" }),
            ui.contextMenus.add("gif-picker", { id: "gif-maker-edit", label: "Edit GIF" })
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },
});
