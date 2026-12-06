const { OptionType, definePlugin, definePluginSettings, ui } = equicord;

const settings = definePluginSettings({
    color: {
        type: OptionType.BOOLEAN,
        description: "Color it red on open",
        default: false,
    },
    open: {
        type: OptionType.BOOLEAN,
        description: "opened by default",
        default: false,
    },
});

let removeBtn: (() => void) | null = null;

definePlugin({
    name: "HideChatButtons",
    description: "Able to hide the chat buttons",
    tags: ["Chat", "Utility"],
    authors: [{ name: "i am me", id: "984392761929256980" }],
    settings,

    start() {
        removeBtn = ui.chatButtons.add("hide-chat-buttons", {
            label: "Toggle Chat Buttons",
            open: settings.store.open,
        });
    },

    stop() {
        removeBtn?.();
        removeBtn = null;
    },
});
