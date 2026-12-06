const { definePlugin, ui } = equicord;

let removeMenu: (() => void) | null = null;

definePlugin({
    name: "NoUnblockToJump",
    description: "Allows you to jump to messages of blocked or ignored users and likely spammers without unblocking them",
    tags: ["Utility"],
    authors: [{ name: "rini", id: "0" }],

    start() {
        removeMenu = ui.contextMenus.add("message", {
            id: "vc-jump-without-unblocking",
            label: "Jump Without Unblocking",
        });
    },

    stop() {
        removeMenu?.();
        removeMenu = null;
    },
});
