const { definePlugin, ui } = equicord;

let removeMenu: (() => void) | null = null;

definePlugin({
    name: "FullSearchContext",
    description: "Makes the message context menu in message search results have all options you'd expect",
    tags: ["Utility"],
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "Syncxv", id: "549244932213309442" },
    ],

    start() {
        removeMenu = ui.contextMenus.add("message", {
            id: "vc-full-search-context",
            label: "Full Search Actions",
        });
    },

    stop() {
        removeMenu?.();
        removeMenu = null;
    },
});
