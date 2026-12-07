const { definePlugin, ui, stores, native } = equicord;

let removeSlot: (() => void) | null = null;

function formatBytes(bytes: number): string {
    if (!Number.isFinite(bytes) || bytes < 0) return "unknown size";
    if (bytes < 1024) return `${bytes} B`;
    if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
    return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
}

definePlugin({
    name: "ZipPreview",
    description: "Previews ZIP contents inside file attachments.",
    tags: ["Chat", "Utility"],
    authors: [{ name: "justjxke", id: "852558183087472640" }],

    start() {
        removeSlot = ui.messageAccessories.add("zip-preview", {
            label: "ZIP Contents Preview",
            onClick(event) {
                const msg = event.channelId && event.messageId
                    ? stores.message(event.channelId, event.messageId)
                    : undefined;
                const attachments: any[] = Array.isArray(msg?.attachments) ? msg.attachments : [];
                const archives = attachments.filter(a => {
                    const name = String(a?.filename ?? "");
                    const ct = String(a?.content_type ?? "");
                    return /\.(zip|jar|apk|epub|docx|xlsx)$/i.test(name) || ct.includes("zip");
                });
                const list = archives.length ? archives : attachments;
                if (!list.length) {
                    native.showToast?.("ZipPreview: no ZIP attachments found on this message.", "info");
                    return;
                }
                const lines = list.map(a => {
                    const name = String(a?.filename || "archive.zip");
                    const size = formatBytes(Number(a?.size ?? -1));
                    const type = a?.content_type ? ` (${a.content_type})` : "";
                    return `• ${name} — ${size}${type}`;
                });
                const firstUrl = String(list[0]?.url || list[0]?.proxy_url || "");
                ui.modals.confirm({
                    title: archives.length ? `ZIP Attachments (${archives.length})` : `Message Attachments (${list.length})`,
                    body: lines.join("\n"),
                    confirmText: firstUrl ? "Open & Copy Link" : "Copy Details",
                    onConfirm() {
                        if (firstUrl) {
                            native.copyToClipboard?.(firstUrl);
                            if (/^https?:\/\//i.test(firstUrl)) native.openExternal?.(firstUrl);
                            native.showToast?.(`ZipPreview: opened & copied ${list[0]?.filename || "archive"} link.`, "success");
                        } else {
                            native.copyToClipboard?.(lines.join("\n"));
                            native.showToast?.("ZipPreview: copied attachment details.", "success");
                        }
                    },
                });
            },
        });
    },

    stop() {
        removeSlot?.();
        removeSlot = null;
    },
});
