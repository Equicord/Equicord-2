import { getContextMessage } from "../viewRaw/messageContext";

const { definePlugin, ui, stores, messages, native } = equicord;

const POPOVER_ID = "copy-file-contents";
const TEXT_MIME_RE = /^(?:text\/|application\/(?:json|xml|javascript|typescript|x-javascript|x-yaml|yaml|toml|x-sh|sql))/i;
const TEXT_EXT_RE = /\.(?:txt|md|markdown|json|jsonc|js|mjs|cjs|ts|mts|cts|jsx|tsx|rs|py|log|csv|tsv|xml|ya?ml|toml|css|scss|less|html?|sh|bash|zsh|bat|cmd|ps1|c|h|cpp|cc|cxx|hpp|cs|java|kt|kts|go|rb|php|sql|ini|cfg|conf|env|diff|patch|vue|svelte|lua|zig|swift|gradle|properties|gitignore|dockerfile|makefile|lock)$/i;
const MAX_COPY_BYTES = 5 * 1024 * 1024;

let removePopover: (() => void) | null = null;
let resetTimer: number | undefined;

function isTextAttachment(att: any): boolean {
    if (!att?.url) return false;
    const contentType = String(att.content_type ?? "");
    const filename = String(att.filename ?? "");
    return TEXT_MIME_RE.test(contentType) || TEXT_EXT_RE.test(filename);
}

function findTextAttachment(msg: Record<string, any> | undefined): any {
    if (!msg) return undefined;
    const direct = Array.isArray(msg.attachments) ? msg.attachments.find(isTextAttachment) : undefined;
    if (direct) return direct;
    const snapAtts = msg.message_snapshots?.[0]?.message?.attachments;
    return Array.isArray(snapAtts) ? snapAtts.find(isTextAttachment) : undefined;
}

function flashCopiedFeedback(): void {
    if (resetTimer !== undefined) {
        clearTimeout(resetTimer);
        resetTimer = undefined;
    }
    ui.messagePopover.update(POPOVER_ID, {
        icon: "icons/CheckmarkSmall.svg",
        tooltip: "Copied!",
        color: "positive",
    });
    resetTimer = setTimeout(() => {
        resetTimer = undefined;
        ui.messagePopover.update(POPOVER_ID, {
            icon: "icons/Copy.svg",
            tooltip: "Copy File Contents",
            color: "default",
        });
    }, 2000);
}

definePlugin({
    name: "CopyFileContents",
    description: "Adds a button to text file attachments to copy their contents",
    tags: ["Utility"],
    authors: [
        { name: "Obsidian", id: "683171006717755446" },
        { name: "Nuckyz", id: "235834946571337729" },
    ],

    start() {
        removePopover = ui.messagePopover.add(POPOVER_ID, {
            icon: "icons/Copy.svg",
            tooltip: "Copy File Contents",
            async onClick(event) {
                const msg = await getContextMessage(event);
                const att = findTextAttachment(msg);
                if (!att?.url) {
                    native.showToast?.("CopyFileContents: no text attachment on message", "info");
                    return;
                }
                if (typeof att.size === "number" && att.size > MAX_COPY_BYTES) {
                    native.showToast?.("File too large to copy", "warning");
                    return;
                }
                void fetch(String(att.url))
                    .then(response => {
                        if (!response.ok) throw new Error(`Attachment HTTP ${response.status}`);
                        return response.text();
                    })
                    .then(text => {
                        if (!native.copyToClipboard?.(text)) throw new Error("Clipboard unavailable");
                        flashCopiedFeedback();
                        native.showToast?.(`Copied ${text.length} chars from ${att.filename || "file"}`, "success");
                    })
                    .catch(() => native.showToast?.("CopyFileContents: fetch failed", "danger"));
            },
        });
    },

    stop() {
        if (resetTimer !== undefined) {
            clearTimeout(resetTimer);
            resetTimer = undefined;
        }
        removePopover?.();
        removePopover = null;
    },

    commands: [
        {
            name: "copyfile",
            description: "Fetch a text file attachment from a message and copy its contents to clipboard",
            usage: "/copyfile [messageId]",
            execute(ctx) {
                const msgId = ctx.args[0]?.replace(/\D/g, "");
                const run = async () => {
                    const msg = msgId
                        ? await getContextMessage({ channelId: ctx.channelId, messageId: msgId })
                        : [...stores.messages(ctx.channelId, 30)].reverse().find(m => Boolean(findTextAttachment(m)));
                    const att = findTextAttachment(msg);
                    if (!att?.url) {
                        messages.sendBotMessage(ctx.channelId, "CopyFileContents: no text attachment found.");
                        return;
                    }
                    if (typeof att.size === "number" && att.size > MAX_COPY_BYTES) {
                        messages.sendBotMessage(ctx.channelId, "CopyFileContents: file too large to copy.");
                        return;
                    }
                    const response = await fetch(String(att.url));
                    if (!response.ok) throw new Error(`Attachment HTTP ${response.status}`);
                    const text = await response.text();
                    if (!native.copyToClipboard?.(text)) throw new Error("Clipboard unavailable");
                    messages.sendBotMessage(ctx.channelId, `Copied ${text.length} chars from ${att.filename || "attachment"}.`);
                };
                void run().catch(() => {
                    messages.sendBotMessage(ctx.channelId, "CopyFileContents: failed to fetch attachment.");
                });
                return { cancel: true };
            },
        },
    ],
});
