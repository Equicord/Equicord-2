const { OptionType, definePlugin, definePluginSettings, ui } = equicord;

const settings = definePluginSettings({
    AutoCloseModal: {
        type: OptionType.BOOLEAN,
        description: "Auto close modal when done",
        default: true,
    },
});

let removeBtn: (() => void) | null = null;

definePlugin({
    name: "SekaiStickers",
    description: "Sekai Stickers built in discord originally from github.com/TheOriginalAyaka",
    tags: ["Chat", "Emotes"],
    authors: [{ name: "Mai", id: "722647978577363026" }],
    settings,

    start() {
        removeBtn = ui.chatButtons.add("sekai-stickers", { label: "Sekai Stickers" });
    },

    stop() {
        removeBtn?.();
        removeBtn = null;
    },
});
