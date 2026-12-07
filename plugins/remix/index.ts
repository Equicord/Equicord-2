import { getContextMessage } from "../viewRaw/messageContext";

const { definePlugin, ui, stores, native } = equicord;

const VALID_MEDIA_TYPES = new Set(["image/png", "image/jpeg", "image/jpg", "image/webp", "image/gif", "image/avif"]);
const cleanups: Array<() => void> = [];

function findMediaInMessage(msg: Record<string, any> | undefined): { url: string; name: string; } | null {
    if (!msg) return null;
    if (Array.isArray(msg.attachments)) {
        const img = msg.attachments.find((a: any) => {
            const ct = String(a?.content_type ?? "").toLowerCase().split(";")[0].trim();
            return VALID_MEDIA_TYPES.has(ct) || /\.(?:png|jpe?g|gif|webp|avif)(?:\?|$)/i.test(String(a?.url ?? ""));
        });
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
                icon: "icons/Remix.svg",
                id: "vc-remix",
                label: "Remix",
                onClick(event) {
                    const clip = String(native.readClipboard?.() ?? "").trim();
                    let mediaUrl = /^https?:\/\/\S+$/i.test(clip) ? clip : "";
                    let mediaName = "clipboard image";
                    if (!mediaUrl && event.channelId) {
                        const recent = [...stores.messages(event.channelId, 20)].reverse();
                        for (const m of recent) {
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
                        title: `Remix — ${mediaName}`,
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
                icon: "icons/Remix.svg",
                id: "vc-remix",
                label: "Remix",
                async onClick(event) {
                    const msg = await getContextMessage(event);
                    const found = findMediaInMessage(msg);
                    if (!found) {
                        native.showToast?.("Remix: no image or media attachment found on this message.", "warning");
                        return;
                    }
                    native.copyToClipboard?.(found.url);
                    ui.modals.confirm({
                        title: `Remix — ${found.name}`,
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
