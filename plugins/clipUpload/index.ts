const { definePlugin, ui } = equicord;

let removeMenu: (() => void) | null = null;

definePlugin({
    name: "ClipUpload",
    description: "Adds a button to upload a local video file as a Discord clip.",
    tags: ["Media", "Utility"],
    authors: [
        { name: "qdnx", id: "1374803023506702508" },
        { name: "BachLe2000", id: "624091967625625610" },
        { name: "pandaptable", id: "97153209843335168" },
        { name: "zeyno36", id: "1325431712406179962" },
        { name: "jahsohsani", id: "806442568564604968" },
    ],

    start() {
        removeMenu = ui.contextMenus.add("channel-attach", { id: "clip-upload", label: "Upload Clip File" });
    },

    stop() {
        removeMenu?.();
        removeMenu = null;
    },
});
