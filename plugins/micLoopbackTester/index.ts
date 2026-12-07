const { definePlugin, ui } = equicord;

let removeButton: (() => void) | undefined;

definePlugin({
    name: "MicLoopbackTester",
    description: "Adds mic loopback test icon to the user panel",
    tags: ["Utility", "Voice"],
    authors: [{ name: "Benjii", id: "463702169443368970" }],

    start() {
        removeButton = ui.userArea.add("mic-loopback-tester", {
            icon: "icons/MicrophoneSlash.svg",
            tooltip: "Mic Loopback Unavailable",
            active: false,
            color: "default",
            disabled: true,
        });
    },

    stop() {
        removeButton?.();
        removeButton = undefined;
    },
});
