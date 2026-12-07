const { definePlugin, ui, RestAPI, native } = equicord;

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
        removeMenu = ui.contextMenus.add("channel-attach", {
            icon: "icons/Video.svg",
            id: "clip-upload",
            label: "Send Clip Link",
            onClick(event) {
                const { channelId } = event;
                if (!channelId) {
                    native.showToast?.("Open a channel before uploading a clip.", "warning");
                    return;
                }
                const clip = (native.readClipboard?.() ?? "").trim();
                if (!/^https?:\/\/[^\s?]+\.(?:mp4|webm|mov)(?:\?\S*)?$/i.test(clip)) {
                    ui.modals.alert(
                        "Upload Clip File",
                        "Copy a direct video/clip URL (https://...mp4, .webm, or .mov) to your clipboard, then click \"Send Clip Link\" again to share it in this channel.",
                    );
                    return;
                }
                ui.modals.confirm({
                    title: "Upload Clip",
                    body: `Send this clip link to <#${channelId}>?\n\n${clip}`,
                    confirmText: "Send Clip",
                    onConfirm() {
                        void RestAPI.post({
                            url: `/channels/${channelId}/messages`,
                            body: { content: clip },
                        })
                            .then(() => {
                                native.showToast?.("Clip link posted to channel.", "success");
                            })
                            .catch(() => {
                                native.showToast?.("Failed to send clip to channel.", "danger");
                            });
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
