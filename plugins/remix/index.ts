const { definePlugin, ui, stores, native } = equicord;

const cleanups: Array<() => void> = [];

function findMediaInMessage(msg: Record<string, any> | undefined): { url: string; name: string; } | null {
    if (!msg) return null;
    if (Array.isArray(msg.attachments)) {
        const img = msg.attachments.find((a: any) =>
            String(a?.content_type ?? "").startsWith("image/")
            || /\.(?:png|jpe?g|gif|webp|avif)(?:\?|$)/i.test(String(a?.url ?? "")),
        );
        if (img?.url) {
            return { url: String(img.url), name: String(img.filename || "attachment") };
        }
    }
    if (Array.isArray(msg.embeds)) {
        for (const emb of msg.embeds) {
            const url = emb?.image?.url || emb?.thumbnail?.url;
            if (url) return { url: String(url), name: String(emb.title || "embed") };
        }
    }
    return null;
}

definePlugin({
    name: "RemixRevived",
    description: "Revives Remix and brings it to Desktop",
    tags: ["Customisation", "Fun"],
    authors: [
        { name: "MrDiamond", id: "523338295644782592" },
        { name: "meowabyte", id: "105170831130234880" },
    ],

    start() {
        cleanups.push(
            ui.contextMenus.add("channel-attach", {
                icon: "icons/ImageSparkle.svg",
                id: "remix-upload",
                label: "Remix Image",
                onClick(event) {
                    const clip = String(native.readClipboard?.() ?? "").trim();
                    let mediaUrl = /^https?:\/\/\S+$/i.test(clip) ? clip : "";
                    let mediaName = "clipboard image";
                    if (!mediaUrl && event.channelId) {
                        for (const m of stores.messages(event.channelId, 20).reverse()) {
                            const found = findMediaInMessage(m);
                            if (found) {
                                mediaUrl = found.url;
                                mediaName = found.name;
                                break;
                            }
                        }
                    }
                    if (!mediaUrl) {
                        native.showToast?.("Remix: copy an image URL or select a message with an image first.", "warning");
                        return;
                    }
                    native.copyToClipboard?.(mediaUrl);
                    ui.modals.confirm({
                        title: `Remix Image — ${mediaName}`,
                        body: `Source URL (copied to clipboard):\n${mediaUrl}`,
                        confirmText: "Open Image",
                        onConfirm() {
                            native.openExternal?.(mediaUrl);
                            native.showToast?.("Opened image externally for remixing.", "success");
                        },
                    });
                },
            }),
            ui.contextMenus.add("message", {
                icon: "icons/ImageSparkle.svg",
                id: "remix-message",
                label: "Open Remix Source",
                onClick(event) {
                    const msg = event.channelId && event.messageId
                        ? stores.message(event.channelId, event.messageId)
                        : undefined;
                    const found = findMediaInMessage(msg);
                    if (!found) {
                        native.showToast?.("Remix: no image or media attachment found on this message.", "warning");
                        return;
                    }
                    native.copyToClipboard?.(found.url);
                    ui.modals.confirm({
                        title: `Remix Media — ${found.name}`,
                        body: `Media URL (copied to clipboard):\n${found.url}`,
                        confirmText: "Open Media",
                        onConfirm() {
                            native.openExternal?.(found.url);
                            native.showToast?.("Opened media externally for remixing.", "success");
                        },
                    });
                },
            }),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },
});
