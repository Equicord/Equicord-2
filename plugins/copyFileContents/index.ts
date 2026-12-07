import { getContextMessage } from "../viewRaw/messageContext";

const { definePlugin, ui, stores, messages, native } = equicord;

let removePopover: (() => void) | null = null;

definePlugin({
    name: "CopyFileContents",
    description: "Adds a button to text file attachments to copy their contents",
    tags: ["Utility"],
    authors: [
        { name: "Obsidian", id: "683171006717755446" },
        { name: "Nuckyz", id: "235834946571337729" },
    ],

    start() {
        removePopover = ui.messagePopover.add("copy-file-contents", {
            icon: "icons/Copy.svg",
            tooltip: "Copy File Contents",
            label: "Copy File",
            async onClick(event) {
                const msg = await getContextMessage(event);
                const att = Array.isArray(msg?.attachments)
                    ? msg.attachments.find((a: any) =>
                        String(a?.content_type ?? "").startsWith("text/") ||
                        /\.(txt|md|json|js|ts|rs|py|log|csv|xml|ya?ml|toml|css|html)$/i.test(String(a?.filename ?? "")))
                    : undefined;
                if (!att?.url) {
                    native.showToast?.("CopyFileContents: no text attachment on message", "info");
                    return;
                }
                void fetch(String(att.url))
                    .then(response => {
                        if (!response.ok) throw new Error(`Attachment HTTP ${response.status}`);
                        return response.text();
                    })
                    .then(text => {
                        if (!native.copyToClipboard?.(text)) throw new Error("Clipboard unavailable");
                        native.showToast?.(`Copied ${text.length} chars from ${att.filename || "file"}`, "success");
                    })
                    .catch(() => native.showToast?.("CopyFileContents: fetch failed", "danger"));
            },
        });
    },

    stop() {
        removePopover?.();
        removePopover = null;
    },

    commands: [
        {
            name: "copyfile",
            description: "Fetch a text file attachment from a message and copy its contents to clipboard",
            usage: "/copyfile [messageId]",
            execute(ctx) {
                const msgId = ctx.args[0];
                const msg = msgId
                    ? stores.message(ctx.channelId, msgId)
                    : stores.messages(ctx.channelId, 30).reverse().find(m => Array.isArray(m?.attachments) && m.attachments.length > 0);
                const att = Array.isArray(msg?.attachments)
                    ? msg.attachments.find((a: any) =>
                        String(a?.content_type ?? "").startsWith("text/") ||
                        /\.(txt|md|json|js|ts|rs|py|log|csv|xml|ya?ml|toml|css|html)$/i.test(String(a?.filename ?? "")))
                    : undefined;
                if (!att?.url) {
                    messages.sendBotMessage(ctx.channelId, "CopyFileContents: no text attachment found.");
                    return { cancel: true };
                }
                void fetch(String(att.url))
                    .then(response => {
                        if (!response.ok) throw new Error(`Attachment HTTP ${response.status}`);
                        return response.text();
                    })
                    .then(text => {
                        if (!native.copyToClipboard?.(text)) throw new Error("Clipboard unavailable");
                        messages.sendBotMessage(ctx.channelId, `Copied ${text.length} chars from ${att.filename || "attachment"}.`);
                    })
                    .catch(() => {
                        messages.sendBotMessage(ctx.channelId, "CopyFileContents: failed to fetch attachment.");
                    });
                return { cancel: true };
            },
        },
    ],
});
