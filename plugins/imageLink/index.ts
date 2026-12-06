const { definePlugin } = equicord;

const IMAGE_URL_RE = /^https?:\/\/\S+\.(?:png|jpe?g|gif|webp|avif)(?:\?\S*)?$/i;

definePlugin({
    name: "ImageLink",
    description: "Never hide image links in messages, even if it's the only content",
    authors: [
        { name: "Kyuuhachi", id: "236588665420251137" },
        { name: "Sqaaakoi", id: "259558259491340288" },
    ],
    tags: ["Media", "Appearance"],

    gatewayBefore: {
        MESSAGE_CREATE(msg: Record<string, any>) {
            if (typeof msg?.content !== "string") return;
            const trimmed = msg.content.trim();
            if (!IMAGE_URL_RE.test(trimmed)) return;
            // Discord hides message text when content equals the sole image embed URL;
            // appending a zero-width space keeps the link visibly rendered above the image.
            if (Array.isArray(msg.embeds) && msg.embeds.length > 0 && !msg.content.endsWith("\u200b")) {
                msg.content = `${msg.content}\u200b`;
                return msg;
            }
        },
    },
});
