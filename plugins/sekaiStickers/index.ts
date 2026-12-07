const { OptionType, definePlugin, definePluginSettings, ui, native } = equicord;

const SEKAI_STICKERS_URL = "https://st.ayaka.one/";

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
        removeBtn = ui.chatButtons.add("sekai-stickers", {
            icon: "icons/StickerPlus.svg",
            label: "Sekai Stickers",
            tooltip: "Sekai Stickers",
            onClick() {
                ui.modals.confirm({
                    title: "Sekai Stickers",
                    body: `Create custom Project Sekai stickers at ${SEKAI_STICKERS_URL}.\nAuto-close modal: ${settings.store.AutoCloseModal ? "On" : "Off"}`,
                    confirmText: "Open Sticker Maker",
                    onConfirm() {
                        native.openExternal?.(SEKAI_STICKERS_URL);
                        native.copyToClipboard?.(SEKAI_STICKERS_URL);
                        native.showToast?.("Opened Sekai Stickers maker.", "success");
                    },
                });
            },
        });
    },

    stop() {
        removeBtn?.();
        removeBtn = null;
    },
});
