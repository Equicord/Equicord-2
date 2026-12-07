const { OptionType, definePlugin, definePluginSettings, ui, stores, RestAPI, native } = equicord;

const settings = definePluginSettings({
    noiseSuppression: {
        type: OptionType.BOOLEAN,
        description: "Noise Suppression",
        default: true,
    },
    echoCancellation: {
        type: OptionType.BOOLEAN,
        description: "Echo Cancellation",
        default: true,
    },
});

let removeMenu: (() => void) | null = null;

definePlugin({
    name: "VoiceMessages",
    description: "Allows you to send voice messages like on mobile. To do so, right click the upload button and click Send Voice Message",
    tags: ["Voice"],
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "Vap0r1ze", id: "454072114492866560" },
        { name: "Nickyux", id: "427146305651998721" },
    ],
    settings,

    start() {
        removeMenu = ui.contextMenus.add("channel-attach", {
            icon: "icons/Microphone.svg",
            id: "vc-send-vmsg",
            label: "Send Voice Message",
            onClick(event) {
                const ch = event.channelId ? stores.channel(event.channelId) : undefined;
                const chLabel = ch?.name ? `#${ch.name}` : (event.channelId || "current channel");
                const clip = (native.readClipboard?.() || "").trim();
                const isAudioUrl = /^https?:\/\/\S+\.(ogg|opus|mp3|wav|m4a|webm)(\?\S*)?$/i.test(clip);
                const audioSettings = `Noise Suppression: ${settings.store.noiseSuppression ? "On" : "Off"} | Echo Cancellation: ${settings.store.echoCancellation ? "On" : "Off"}`;
                if (event.channelId && isAudioUrl) {
                    ui.modals.confirm({
                        title: `Send Voice Message to ${chLabel}`,
                        body: `${audioSettings}\n\nSend audio link from clipboard?\n${clip}`,
                        confirmText: "Send Voice Message",
                        onConfirm() {
                            void RestAPI.post({
                                url: `/channels/${event.channelId}/messages`,
                                body: { content: clip },
                            })
                                .then(() => native.showToast?.(`VoiceMessages: sent audio clip to ${chLabel}.`, "success"))
                                .catch(() => native.showToast?.("VoiceMessages: failed to send audio link.", "danger"));
                        },
                    });
                    return;
                }
                ui.modals.confirm({
                    title: `Record Voice Message — ${chLabel}`,
                    body: [
                        audioSettings,
                        "",
                        "Native microphone capture & OggOpus attachment upload require native recorder support.",
                        "Tip: copy an audio URL (.ogg/.opus/.mp3/.wav) to your clipboard and click Send Voice Message again to post it here.",
                    ].join("\n"),
                    confirmText: settings.store.noiseSuppression ? "Disable Noise Suppression" : "Enable Noise Suppression",
                    onConfirm() {
                        settings.store.noiseSuppression = !settings.store.noiseSuppression;
                        native.showToast?.(
                            `VoiceMessages: noise suppression ${settings.store.noiseSuppression ? "enabled" : "disabled"}.`,
                            "info",
                        );
                    },
                });
            },
        });
    },

    stop() {
        removeMenu?.();
        removeMenu = null;
    },
});
