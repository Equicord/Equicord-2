const { definePlugin, ui } = equicord;

let removeDeco: (() => void) | null = null;

definePlugin({
    name: "PinIcon",
    description: "Adds a pin icon to pinned messages",
    tags: ["Appearance", "Chat"],
    authors: [{ name: "i am me", id: "984392761929256980" }],

    start() {
        removeDeco = ui.messageDecorations.add("pin-icon", { label: "Pinned Icon" });
    },

    stop() {
        removeDeco?.();
        removeDeco = null;
    },
});
