const { definePlugin, ui } = equicord;

const cleanups: Array<() => void> = [];

definePlugin({
    name: "RemixRevived",
    description: "Revives Remix and brings it to Desktop",
    tags: ["Customisation", "Fun"],
    authors: [
        { name: "MrDiamond", id: "523338295644782592" },
        { name: "meowabyte", id: "105170831130234880" },
    ],

    start() {
        cleanups.push(
            ui.contextMenus.add("channel-attach", { id: "remix-upload", label: "Remix Image" }),
            ui.contextMenus.add("message", { id: "remix-message", label: "Remix Media" })
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },
});
