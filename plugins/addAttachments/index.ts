const { definePlugin, ui } = equicord;

let removeMenu: (() => void) | null = null;

definePlugin({
    name: "AddAttachments",
    description: "Allows you to add new attachments while editing messages",
    tags: ["Chat", "Utility"],
    authors: [{ name: "Lumap", id: "585278686291427338" }],

    start() {
        removeMenu = ui.contextMenus.add("message", {
            id: "vc-add-attachments",
            label: "Add Attachment While Editing",
        });
    },

    stop() {
        removeMenu?.();
        removeMenu = null;
    },
});
