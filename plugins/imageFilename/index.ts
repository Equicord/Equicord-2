import { getContextMessage } from "../viewRaw/messageContext";

const { OptionType, definePlugin, definePluginSettings, ui, native } = equicord;

const ImageExtensionRe = /\.(png|jpg|jpeg|gif|webp|avif)$/i;
const GifHostRegex = /^(.+?\.)?(tenor|giphy|imgur)\.com$/i;

let removeSlot: (() => void) | null = null;

function getTitle(src: string, fallbackFilename?: string): string | undefined {
    try {
        const url = new URL(src);
        const isGifHost = GifHostRegex.test(url.hostname);
        const isGifExt = /\.gif$/i.test(url.pathname) || (fallbackFilename ? /\.gif$/i.test(fallbackFilename) : false);
        if (!isGifHost && !ImageExtensionRe.test(url.pathname) && !fallbackFilename) return undefined;
        if (isGifHost || isGifExt || settings.store.showFullUrl) return src;
        return fallbackFilename || url.pathname.split("/").pop() || src;
    } catch {
        return settings.store.showFullUrl ? src : (fallbackFilename || src);
    }
}

const settings = definePluginSettings({
    showFullUrl: {
        description: "Show the full URL of the image instead of just the file name. Always enabled for GIFs because they usually have no meaningful file name",
        type: OptionType.BOOLEAN,
        default: false,
        onChange(value) {
            if (removeSlot) {
                ui.messageAccessories.update("image-filename", {
                    showFullUrl: value,
                    tooltip: value ? "Copy full image & GIF URLs" : "Copy image filenames (full URL for GIFs)",
                });
            }
        },
    },
});

definePlugin({
    name: "ImageFilename",
    description: "Display the file name of images & GIFs as a tooltip when hovering over them",
    tags: ["Media", "Utility"],
    authors: [{ name: "V", id: "343383572805058560" }],
    settings,

    start() {
        removeSlot = ui.messageAccessories.add("image-filename", {
            icon: "icons/ImageFile.svg",
            label: "Image Filename Tooltip",
            tooltip: settings.store.showFullUrl ? "Copy full image & GIF URLs" : "Copy image filenames (full URL for GIFs)",
            showFullUrl: settings.store.showFullUrl,
            async onClick(event) {
                const msg = await getContextMessage(event);
                const items: string[] = [];
                if (Array.isArray(msg?.attachments)) {
                    for (const a of msg.attachments) {
                        const u = a?.url || a?.proxy_url;
                        const filename = typeof a?.filename === "string" ? a.filename : undefined;
                        const isImage = String(a?.content_type ?? "").startsWith("image/")
                            || ImageExtensionRe.test(filename ?? "");
                        if (isImage && typeof u === "string" && u) {
                            const title = getTitle(u, filename);
                            if (title) items.push(title);
                        }
                    }
                }
                if (Array.isArray(msg?.embeds)) {
                    for (const e of msg.embeds) {
                        const u = e?.type === "gifv"
                            ? (e?.url || e?.video?.url || e?.thumbnail?.url)
                            : (e?.image?.url || e?.thumbnail?.url);
                        if (typeof u === "string" && u) {
                            const title = getTitle(u);
                            if (title) items.push(title);
                        }
                    }
                }
                if (items.length > 0) {
                    const text = items.join("\n");
                    native.copyToClipboard?.(text);
                    native.showToast?.(
                        items.length === 1
                            ? `ImageFilename: copied ${items[0]}`
                            : `ImageFilename: copied ${items.length} media filename(s)`,
                        "success",
                    );
                    return;
                }
                native.showToast?.("This message has no images.", "info");
            },
        });
    },

    stop() {
        removeSlot?.();
        removeSlot = null;
    },
});
