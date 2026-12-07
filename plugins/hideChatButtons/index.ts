const { OptionType, definePlugin, definePluginSettings, ui, native } = equicord;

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
let buttonsVisible = false;

function applyChatButtonsVisibility(visible: boolean): number {
    let changed = 0;
    for (const entry of ui.chatButtons.list()) {
        if (entry.id === "hide-chat-buttons") continue;
        if (ui.setHidden(entry.slot, entry.id, !visible, entry.owner)) changed++;
    }
    return changed;
}

definePlugin({
    name: "HideChatButtons",
    description: "Able to hide the chat buttons",
    tags: ["Chat", "Utility"],
    authors: [{ name: "i am me", id: "984392761929256980" }],
    settings,

    start() {
        buttonsVisible = Boolean(settings.store.open);
        removeBtn = ui.chatButtons.add("hide-chat-buttons", {
            label: "Toggle Chat Buttons",
            open: settings.store.open,
            onClick() {
                buttonsVisible = !buttonsVisible;
                settings.store.open = buttonsVisible;
                const affected = applyChatButtonsVisibility(buttonsVisible);
                native.showToast?.(
                    buttonsVisible
                        ? `HideChatButtons: showing ${affected} chat button(s)`
                        : `HideChatButtons: hid ${affected} chat button(s)`,
                    "info",
                );
            },
        });
    },

    stop() {
        applyChatButtonsVisibility(true);
        removeBtn?.();
        removeBtn = null;
    },
});
