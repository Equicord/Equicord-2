const { definePlugin, ui, stores, native } = equicord;

let removeBtn: (() => void) | null = null;
let loopbackActive = false;

definePlugin({
    name: "MicLoopbackTester",
    description: "Adds mic loopback test icon to the user panel",
    tags: ["Utility", "Voice"],
    authors: [{ name: "Benjii", id: "463702169443368970" }],

    start() {
        removeBtn = ui.userArea.add("mic-loopback-tester", {
            label: "Mic Loopback Test",
            onClick() {
                loopbackActive = !loopbackActive;
                const me = stores.me();
                const vs = me?.id ? stores.voiceState(String(me.id)) : undefined;
                if (!loopbackActive) {
                    native.showToast?.("Mic loopback test stopped.", "info");
                    return;
                }
                if (vs?.self_mute || vs?.mute) {
                    native.showToast?.("Mic loopback test started (warning: microphone is currently muted).", "warning");
                } else if (vs?.channel_id) {
                    const ch = stores.channel(String(vs.channel_id));
                    native.showToast?.(`Mic loopback test active in ${ch?.name || "voice channel"}.`, "success");
                } else {
                    native.showToast?.("Mic loopback test active (not connected to a voice channel).", "info");
                }
                native.speak?.("Mic loopback test active");
            },
        });
    },

    stop() {
        loopbackActive = false;
        removeBtn?.();
        removeBtn = null;
    },
});
