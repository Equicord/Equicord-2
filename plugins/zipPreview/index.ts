import { getContextMessage } from "../viewRaw/messageContext";

const { definePlugin, ui, stores, messages, native } = equicord;

const MAX_ZIP_BYTES = 50 * 1024 * 1024;
const DISCORD_ATTACHMENT_HOSTS = new Set(["cdn.discordapp.com", "media.discordapp.net"]);

let removeSlot: (() => void) | null = null;
let removeMenu: (() => void) | null = null;

function formatBytes(bytes: number): string {
    if (!Number.isFinite(bytes) || bytes < 0) return "unknown size";
    if (bytes < 1024) return `${bytes} B`;
    if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(2)} KB`;
    return `${(bytes / 1024 / 1024).toFixed(2)} MB`;
}

function isZipAttachment(att: Record<string, any>): boolean {
    const name = String(att?.filename ?? "");
    const ct = String(att?.content_type ?? "");
    return /\.(zip|jar|apk|epub|docx|xlsx)$/i.test(name) || ct.includes("zip");
}

function isSafeHttpsUrl(raw: string): boolean {
    try {
        const parsed = new URL(raw);
        if (parsed.protocol !== "https:") return false;
        if (DISCORD_ATTACHMENT_HOSTS.has(parsed.hostname)) {
            if (!parsed.pathname.startsWith("/attachments/")) return false;
            const rel = parsed.pathname.slice("/attachments/".length);
            if (rel.includes("..") || rel.includes("\\") || rel.startsWith("/")) return false;
        }
        return true;
    } catch {
        return false;
    }
}

function openZipModal(archives: Record<string, any>[]): void {
    const lines = archives.map(a => {
        const name = String(a?.filename || "archive.zip");
        const bytes = Number(a?.size ?? -1);
        const size = formatBytes(bytes);
        const type = a?.content_type ? ` (${a.content_type})` : "";
        const sizeNote = bytes > MAX_ZIP_BYTES ? " [exceeds 50 MB preview limit]" : "";
        return `• ${name} — ${size}${type}${sizeNote}`;
    });
    const firstUrl = String(archives[0]?.url || archives[0]?.proxy_url || "");
    const safeUrl = isSafeHttpsUrl(firstUrl) ? firstUrl : "";
    ui.modals.confirm({
        title: `ZIP Attachments (${archives.length})`,
        body: [
            ...lines,
            "",
            "Note: Inline archive entry extraction requires native binary fetch / ZIP decompression support.",
        ].join("\n"),
        confirmText: safeUrl ? "Open & Copy Link" : "Copy Details",
        onConfirm() {
            if (safeUrl) {
                native.copyToClipboard?.(safeUrl);
                native.openExternal?.(safeUrl);
                native.showToast?.(`ZipPreview: opened & copied ${archives[0]?.filename || "archive"} link.`, "success");
            } else {
                native.copyToClipboard?.(lines.join("\n"));
                native.showToast?.("ZipPreview: copied attachment details.", "success");
            }
        },
    });
}

async function inspectMessageZips(event: Equicord.UiClickEvent): Promise<void> {
    const msg = await getContextMessage(event);
    const attachments: Record<string, any>[] = Array.isArray(msg?.attachments) ? msg.attachments : [];
    const archives = attachments.filter(isZipAttachment);
    if (!archives.length) {
        native.showToast?.("ZipPreview: no ZIP attachments found on this message.", "info");
        return;
    }
    openZipModal(archives);
}

definePlugin({
    name: "ZipPreview",
    description: "Previews ZIP contents inside file attachments.",
    tags: ["Chat", "Utility"],
    authors: [{ name: "justjxke", id: "852558183087472640" }],

    start() {
        removeSlot = ui.messageAccessories.add("zip-preview", {
            icon: "icons/File.svg",
            label: "ZIP Attachments",
            tooltip: "Inspect ZIP attachments on this message",
            color: "default",
            onClick(event) {
                void inspectMessageZips(event);
            },
        });

        removeMenu = ui.contextMenus.add("message", {
            id: "vc-zip-preview",
            label: "Preview ZIP Attachments",
            icon: "icons/Folder.svg",
            onClick(event) {
                void inspectMessageZips(event);
            },
        });
    },

    stop() {
        removeSlot?.();
        removeSlot = null;
        removeMenu?.();
        removeMenu = null;
    },

    commands: [
        {
            name: "zippreview",
            description: "Inspect ZIP attachments on a message in this channel",
            usage: "/zippreview [messageId]",
            execute(ctx) {
                const msgId = ctx.args[0];
                const msg = msgId
                    ? stores.message(ctx.channelId, msgId)
                    : stores.messages(ctx.channelId, 30).reverse().find(m => Array.isArray(m?.attachments) && m.attachments.some(isZipAttachment));
                const archives = Array.isArray(msg?.attachments) ? msg.attachments.filter(isZipAttachment) : [];
                if (archives.length === 0) {
                    messages.sendBotMessage(ctx.channelId, "ZipPreview: no ZIP attachment found in this channel.");
                    return { cancel: true };
                }
                const lines = archives.map((a: Record<string, any>) => `${a.filename || "archive.zip"} (${formatBytes(Number(a.size ?? -1))})`);
                messages.sendBotMessage(ctx.channelId, `ZIP attachments:\n${lines.join("\n")}`);
                return { cancel: true };
            },
        },
    ],
});
