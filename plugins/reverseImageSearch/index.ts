const { definePlugin, native } = equicord;

const ENGINES: Record<string, string> = {
    google: "https://lens.google.com/uploadbyurl?url=",
    yandex: "https://yandex.com/images/search?rpt=imageview&url=",
    saucenao: "https://saucenao.com/search.php?url=",
    iqdb: "https://iqdb.org/?url=",
    bing: "https://www.bing.com/images/search?view=detailv2&iss=sbi&q=imgurl:",
    tineye: "https://www.tineye.com/search?url=",
    imgops: "https://imgops.com/start?url=",
};

const lastImageByChannel = new Map<string, string>();

definePlugin({
    name: "ReverseImageSearch",
    description: "Adds ImageSearch to image context menus",
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "Nuckyz", id: "235834946571337729" },
    ],
    tags: ["Media", "Utility"],

    stop() {
        lastImageByChannel.clear();
    },

    gateway: {
        MESSAGE_CREATE(msg: Record<string, any>) {
            const ch = msg?.channel_id;
            if (typeof ch !== "string") return;
            const att = Array.isArray(msg.attachments)
                ? msg.attachments.find((a: any) => a?.content_type?.startsWith?.("image/") || /\.(png|jpe?g|gif|webp)$/i.test(a?.filename ?? ""))
                : null;
            const url = att?.url ?? msg.embeds?.[0]?.image?.url ?? msg.embeds?.[0]?.thumbnail?.url;
            if (typeof url === "string" && url.startsWith("https://")) {
                lastImageByChannel.set(ch, url);
            }
        },
    },

    onBeforeMessageSend(channelId, message) {
        const m = message.content?.trim().match(/^\/ris(?:\s+(google|yandex|saucenao|iqdb|bing|tineye|imgops))?(?:\s+(https?:\/\/\S+))?$/i);
        if (!m) return;
        const engineKey = (m[1] ?? "google").toLowerCase();
        const imgUrl = m[2] ?? lastImageByChannel.get(channelId);
        if (!imgUrl) {
            native.showToast?.("ReverseImageSearch: no recent image found in this channel (or pass an image URL).");
            return { cancel: true };
        }
        const base = ENGINES[engineKey] ?? ENGINES.google;
        native.openExternal?.(`${base}${encodeURIComponent(imgUrl)}`);
        return { cancel: true };
    },
});
