import { getContextMessage } from "../viewRaw/messageContext";

const { OptionType, definePlugin, definePluginSettings, ui, native } = equicord;

const settings = definePluginSettings({
    showFullUrl: {
        description: "Show the full URL of the image instead of just the file name. Always enabled for GIFs because they usually have no meaningful file name",
        type: OptionType.BOOLEAN,
        default: false,
    },
});

let removeSlot: (() => void) | null = null;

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
            showFullUrl: settings.store.showFullUrl,
            async onClick(event) {
                const msg = await getContextMessage(event);
                const items: string[] = [];
                const pushMedia = (url: string, filename?: string) => {
                    const isGif = /\.gif(\?|$)/i.test(url) || (filename ? /\.gif$/i.test(filename) : false);
                    if (settings.store.showFullUrl || isGif || !filename) {
                        items.push(url);
                    } else {
                        items.push(filename);
                    }
                };
                if (Array.isArray(msg?.attachments)) {
                    for (const a of msg.attachments) {
                        const u = a?.url || a?.proxy_url;
                        const isImage = String(a?.content_type ?? "").startsWith("image/")
                            || /\.(?:png|jpe?g|webp|gif|avif|bmp|svg)$/i.test(a?.filename ?? "");
                        if (isImage && typeof u === "string" && u) pushMedia(u, typeof a?.filename === "string" ? a.filename : undefined);
                    }
                }
                if (Array.isArray(msg?.embeds)) {
                    for (const e of msg.embeds) {
                        const u = e?.image?.url || e?.thumbnail?.url;
                        if (typeof u === "string" && u) {
                            const cleanName = u.split("?")[0].split("/").pop();
                            pushMedia(u, cleanName);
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
