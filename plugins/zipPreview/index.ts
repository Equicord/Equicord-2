const { definePlugin, ui } = equicord;

let removeSlot: (() => void) | null = null;

definePlugin({
    name: "ZipPreview",
    description: "Previews ZIP contents inside file attachments.",
    tags: ["Chat", "Utility"],
    authors: [{ name: "justjxke", id: "852558183087472640" }],

    start() {
        removeSlot = ui.messageAccessories.add("zip-preview", {
            label: "ZIP Contents Preview",
        });
    },

    stop() {
        removeSlot?.();
        removeSlot = null;
    },
});
