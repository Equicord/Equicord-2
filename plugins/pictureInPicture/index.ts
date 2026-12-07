const { OptionType, definePlugin, definePluginSettings, ui, stores, native } = equicord;

const settings = definePluginSettings({
    loop: {
        description: "Whether to make the PiP video loop or not",
        type: OptionType.BOOLEAN,
        default: true,
        restartNeeded: false,
    },
});

function findVideoUrl(channelId?: string, messageId?: string): string {
    if (!channelId || !messageId) return "";
    const msg = stores.message(channelId, messageId);
    if (!msg) return "";
    if (Array.isArray(msg.attachments)) {
        const video = msg.attachments.find((a: any) =>
            String(a?.content_type ?? "").startsWith("video/")
            || /\.(?:mp4|webm|mov|mkv|m4v)(?:\?|$)/i.test(String(a?.url ?? "")),
        );
        if (video?.url) return String(video.url);
    }
    if (Array.isArray(msg.embeds)) {
        const emb = msg.embeds.find((e: any) => e?.video?.url);
        if (emb?.video?.url) return String(emb.video.url);
    }
    return "";
}

let removeSlot: (() => void) | null = null;

definePlugin({
    name: "PictureInPicture",
    description: "Adds picture in picture to videos (next to the Download button)",
    tags: ["Media", "Utility"],
    authors: [{ name: "Lumap", id: "585278686291427338" }],
    settings,

    start() {
        removeSlot = ui.messagePopover.add("picture-in-picture", {
            label: "Picture in Picture",
            loop: settings.store.loop,
            onClick(event) {
                const videoUrl = findVideoUrl(event.channelId, event.messageId);
                if (videoUrl) {
                    native.openExternal?.(videoUrl);
                    native.copyToClipboard?.(videoUrl);
                    native.showToast?.(
                        `Opened video for PiP (loop ${settings.store.loop ? "on" : "off"}): ${videoUrl}`,
                        "success",
                    );
                    return;
                }
                settings.store.loop = !settings.store.loop;
                native.showToast?.(
                    `Picture in Picture: no video on message; loop ${settings.store.loop ? "enabled" : "disabled"}.`,
                    "info",
                );
            },
        });
    },

    stop() {
        removeSlot?.();
        removeSlot = null;
    },
});
