const { definePlugin, ui } = equicord;

let removeBtn: (() => void) | null = null;

definePlugin({
    name: "MicLoopbackTester",
    description: "Adds mic loopback test icon to the user panel",
    tags: ["Utility", "Voice"],
    authors: [{ name: "Benjii", id: "463702169443368970" }],

    start() {
        removeBtn = ui.userArea.add("mic-loopback-tester", { label: "Mic Loopback Test" });
    },

    stop() {
        removeBtn?.();
        removeBtn = null;
    },
});
