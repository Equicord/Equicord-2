import { getContextMessage } from "../viewRaw/messageContext";

const { definePlugin, ui, native } = equicord;

let removeDeco: (() => void) | null = null;

definePlugin({
    name: "PinIcon",
    description: "Adds a pin icon to pinned messages",
    tags: ["Appearance", "Chat"],
    authors: [{ name: "i am me", id: "984392761929256980" }],

    start() {
        removeDeco = ui.messageDecorations.add("pin-icon", {
            icon: "icons/Pin.svg",
            iconOnly: true,
            tooltip: "Pinned message",
            label: "Pin Status",
            async onClick(event) {
                const message = await getContextMessage(event);
                if (!message) {
                    native.showToast?.("Could not load the selected message.", "warning");
                    return;
                }
                native.showToast?.(message.pinned ? "This message is pinned." : "This message is not pinned.", "info");
            },
        });
    },

    stop() {
        removeDeco?.();
        removeDeco = null;
    },
});
