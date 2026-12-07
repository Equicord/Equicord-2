import { getContextMessage } from "../viewRaw/messageContext";

const { OptionType, definePlugin, definePluginSettings, ui, native } = equicord;

const settings = definePluginSettings({
    loop: {
        description: "Whether to make the PiP video loop or not",
        type: OptionType.BOOLEAN,
        default: true,
        restartNeeded: false,
    },
});

async function findVideoUrl(event: Equicord.UiClickEvent): Promise<string> {
    const msg = await getContextMessage(event);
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
            icon: "icons/WindowTop.svg",
            tooltip: "Picture in Picture",
            label: "Picture in Picture",
            loop: settings.store.loop,
            async onClick(event) {
                const videoUrl = await findVideoUrl(event);
                if (videoUrl.startsWith("https://") && native.openExternal) {
                    native.openExternal?.(videoUrl);
                    native.copyToClipboard?.(videoUrl);
                    native.showToast?.("Opened video in your browser.", "info");
                    return;
                }
                native.showToast?.("This message has no video.", "info");
            },
        });
    },

    stop() {
        removeSlot?.();
        removeSlot = null;
    },
});
